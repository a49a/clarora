//! Shared fixture helpers for `e2e` workflows and native GUI diagnostic runners.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
    time::{Duration, Instant},
};

/// Resolve the sibling `clarora-gpui` binary next to the running `e2e` executable.
pub fn clarora_binary() -> Result<PathBuf> {
    let name = if cfg!(windows) {
        "clarora-gpui.exe"
    } else {
        "clarora-gpui"
    };
    let exe = std::env::current_exe()?
        .parent()
        .context("缺少可执行文件目录")?
        .join(name);
    ensure!(
        exe.is_file(),
        "需要先构建 clarora-gpui（例如 cargo build --locked --bins）：{}",
        exe.display()
    );
    Ok(exe)
}

/// Create an isolated run directory under `root` with a unique suffix.
pub fn make_run_dir(root: &Path, prefix: &str) -> Result<PathBuf> {
    let out = root.join(format!("{prefix}-{}", clarora_gpui::data::id()));
    fs::create_dir_all(&out)?;
    Ok(out)
}

/// Gate macOS-only GUI probes behind `debug_assertions` and `CLARORA_GUI_MEMORY_CHECK=1`.
/// Returns `true` when the probe should execute, or pushes a skipped result and returns `false`.
/// Whether a hidden native window can run in this process environment.
pub fn gui_available() -> bool {
    cfg!(debug_assertions)
        && cfg!(target_os = "macos")
        && std::env::var("CLARORA_GUI_MEMORY_CHECK").as_deref() == Ok("1")
}

pub fn require_macos_gui(workflow: &str, results: &mut Vec<Value>) -> bool {
    if gui_available() {
        return true;
    }
    results.push(json!({
        "workflow": workflow,
        "passed": true,
        "skipped": true,
        "reason": "Requires macOS graphical session and CLARORA_GUI_MEMORY_CHECK=1"
    }));
    false
}

/// Outcome of launching a hidden-window `clarora-gpui` diagnostic probe.
pub struct NativeProbeRun {
    pub status: ExitStatus,
    pub report_path: PathBuf,
    pub report: Value,
    pub elapsed: Duration,
}

/// Launch `clarora-gpui <flag> <out>`, wait with timeout via `native_diagnostic::run`,
/// and parse `<out>/<report_file>` as JSON.
pub fn run_native_probe(
    root: &Path,
    dir_prefix: &str,
    flag: &str,
    report_file: &str,
    timeout: Duration,
    configure: impl FnOnce(&mut Command, &Path, &Path) -> Result<()>,
) -> Result<NativeProbeRun> {
    let out = make_run_dir(root, dir_prefix)?;
    let exe = clarora_binary()?;
    let mut command = Command::new(&exe);
    command.arg(flag).arg(&out);
    configure(&mut command, &exe, &out)?;
    let started = Instant::now();
    let status = super::native_diagnostic::run(command, &out, timeout)?;
    let report_path = out.join(report_file);
    let report: Value = serde_json::from_slice(
        &fs::read(&report_path)
            .with_context(|| format!("原生验收缺少报告：{}", report_path.display()))?,
    )?;
    Ok(NativeProbeRun {
        status,
        report_path,
        report,
        elapsed: started.elapsed(),
    })
}

/// Append a passing evidence entry and flush the JSON evidence file under `root`.
pub fn record_evidence(
    root: &Path,
    file_name: &str,
    evidence: &mut Vec<Value>,
    case: &str,
    details: Value,
) -> Result<()> {
    evidence.push(json!({"case": case, "passed": true, "details": details}));
    fs::write(root.join(file_name), serde_json::to_vec_pretty(evidence)?)?;
    Ok(())
}
