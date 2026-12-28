//! Every native child is reaped, has independent logs, and must publish a completed lifecycle.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};
struct Running(Option<Child>);
impl Drop for Running {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
fn failure_details(command: &Command, out: &Path, status: ExitStatus) -> String {
    let log = out.join("stderr.log");
    let mut bytes = Vec::new();
    if let Ok(file) = fs::File::open(&log) {
        let _ = file.take(4096).read_to_end(&mut bytes);
    }
    let message = String::from_utf8_lossy(&bytes);
    let code = status
        .code()
        .map(|value| value.to_string())
        .unwrap_or_else(|| status.to_string());
    // Don't include environment overrides in diagnostics.
    let mut replay = Command::new(command.get_program());
    replay.args(command.get_args());
    format!(
        "退出码 {code}，stderr.log 摘要 {}\n完整日志 {}\n复现命令 {replay:?}",
        if message.trim().is_empty() {
            "（无输出）"
        } else {
            message.trim()
        },
        log.display()
    )
}

pub fn run(mut command: Command, out: &Path, timeout: Duration) -> Result<ExitStatus> {
    fs::create_dir_all(out)?;
    let started = Instant::now();
    // Selector variables belong to one child, even when the parent environment
    // was used to run a focused scenario earlier.
    for key in [
        "CLARORA_FLASHCARD_KEYS_CHECK",
        "CLARORA_CHATGPT_SETTINGS_CHECK",
        "CLARORA_DIAGNOSTIC_FAIL_AFTER_POLLS",
    ] {
        if !command.get_envs().any(|(k, _)| k == key) {
            command.env_remove(key);
        }
    }

    let invocation = json!({"executable":command.get_program().to_string_lossy(),"args":command.get_args().map(|v|v.to_string_lossy().into_owned()).collect::<Vec<_>>(),"timeout_seconds":timeout.as_secs_f64()});
    fs::write(
        out.join("native-invocation.json"),
        serde_json::to_vec_pretty(&invocation)?,
    )?;
    let mut pid = None;
    let mut reaped = false;
    let result = (|| -> Result<ExitStatus> {
        command
            .stdin(Stdio::null())
            .stdout(fs::File::create(out.join("stdout.log"))?)
            .stderr(fs::File::create(out.join("stderr.log"))?);
        let mut running = Running(Some(command.spawn()?));
        pid = running.0.as_ref().map(Child::id);
        let status = loop {
            if let Some(status) = running.0.as_mut().unwrap().try_wait()? {
                running.0 = None;
                reaped = true;
                break status;
            }
            if started.elapsed() >= timeout {
                let mut child = running.0.take().unwrap();
                let _ = child.kill();
                reaped = child.wait().is_ok();
                anyhow::bail!("原生诊断超时：{}", out.display());
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let path = out.join("diagnostic-run.json");
        let bytes = fs::read(&path).with_context(|| {
            format!(
                "无法读取诊断生命周期报告 {}，{}",
                path.display(),
                failure_details(&command, out, status)
            )
        })?;
        let lifecycle: Value = serde_json::from_slice(&bytes).with_context(|| {
            format!(
                "诊断生命周期报告无效 {}，{}",
                path.display(),
                failure_details(&command, out, status)
            )
        })?;
        ensure!(
            status.success() && lifecycle["passed"] == true && lifecycle["cleanup"] == true,
            "原生诊断失败，{}。{}",
            lifecycle["error"].as_str().unwrap_or("请检查生命周期报告"),
            failure_details(&command, out, status)
        );
        Ok(status)
    })();
    fs::write(
        out.join("native-process.json"),
        serde_json::to_vec_pretty(
            &json!({"passed":result.is_ok(),"pid":pid,"child_reaped":reaped,"seconds":started.elapsed().as_secs_f64(),"error":result.as_ref().err().map(|e|format!("{e:#}")),"invocation":invocation}),
        )?,
    )?;
    result
}
