//! Repeatable native navigation E2E, with its SQLite/media/HTTP/report artifacts retained.
use super::fixtures;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "原生后台任务与音频学习：下载/字幕生成翻译/切组切音频/独立取消/合并与恢复";
    if !fixtures::require_macos_gui(workflow, results) {
        return Ok(());
    }
    let run = fixtures::run_native_probe(
        root,
        "native-model-navigation",
        "--model-navigation-check",
        "model-navigation-report.json",
        Duration::from_secs(150),
        |command, _, out| {
            command.arg("--data-dir").arg(out.join("library"));
            Ok(())
        },
    )?;
    let (status, path, report) = (run.status, run.report_path, run.report);
    let elapsed_secs = run.elapsed.as_secs_f64();
    ensure!(
        status.success()
            && report["passed"] == true
            && report["cases"].as_array().is_some_and(|v| v.len() >= 24),
        "native model navigation failed: {}",
        path.display()
    );
    results.push(json!({"workflow":workflow,"passed":true,"report":path,"seconds":elapsed_secs}));
    Ok(())
}
