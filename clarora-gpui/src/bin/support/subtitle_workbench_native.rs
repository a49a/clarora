//! Run the actual hidden AppView against isolated subtitle and loopback-AI fixtures.
use super::fixtures;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow =
        "原生字幕工作台：窄栏视图/纯英文复制/固定引用/空与超限保护/显式AI发送及SQLite重开";
    if !fixtures::require_macos_gui(workflow, results) {
        return Ok(());
    }
    let run = fixtures::run_native_probe(
        root,
        "native-subtitle-workbench",
        "--subtitle-workbench-check",
        "subtitle-workbench-report.json",
        Duration::from_secs(60),
        |command, _, out| {
            command.arg("--data-dir").arg(out.join("library"));
            Ok(())
        },
    )?;
    let (status, report_path, report) = (run.status, run.report_path, run.report);
    let elapsed_secs = run.elapsed.as_secs_f64();
    ensure!(
        status.success() && report["passed"] == true,
        "字幕工作台原生验收失败，详见{}",
        report_path.display()
    );
    ensure!(
        report["cases"]
            .as_array()
            .is_some_and(|cases| cases.len() >= 12),
        "原生字幕工作台检查未覆盖全部流程"
    );
    results.push(
        json!({"workflow":workflow,"passed":true,"report":report_path,"seconds":elapsed_secs}),
    );
    Ok(())
}
