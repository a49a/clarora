//! Hidden-window native UI smoke. Windows CI runs this without macOS-only pointer probes.
use super::*;

pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "原生窗口冒烟 → 核心页面导航 / 助手开关";
    if !cfg!(debug_assertions) || !cfg!(any(target_os = "macos", target_os = "windows")) {
        results.push(json!({"workflow":workflow,"passed":true,"skipped":true,"reason":"Requires a debug desktop graphical session"}));
        return Ok(());
    }
    let run = fixtures::run_native_probe(
        root,
        "native-ui-smoke",
        "--ui-smoke-check",
        "ui-smoke-report.json",
        Duration::from_secs(90),
        |command, _, out| {
            command.arg("--data-dir").arg(out.join("library"));
            Ok(())
        },
    )?;
    ensure!(
        run.status.success()
            && run.report["passed"] == true
            && run.report["actual_window"] == true
            && run.report["cases"]
                .as_array()
                .is_some_and(|cases| cases.len() >= 9),
        "原生窗口冒烟失败：{}",
        run.report_path.display()
    );
    results.push(json!({
        "workflow": workflow,
        "passed": true,
        "report": run.report_path,
        "seconds": run.elapsed.as_secs_f64()
    }));
    Ok(())
}
