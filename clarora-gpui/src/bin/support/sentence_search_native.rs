//! Actual AppView + libmpv + isolated SQLite/SRT; not physical keyboard input.
use super::fixtures;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "句型搜索原生输入/取消/连续试听/键盘与模块隔离";
    if !fixtures::require_macos_gui(workflow, results) {
        return Ok(());
    }
    let run = fixtures::run_native_probe(
        root,
        "native-sentence-search",
        "--sentence-search-check",
        "sentence-search-native.json",
        Duration::from_secs(45),
        |_, _, _| Ok(()),
    )?;
    let (status, report_path, report) = (run.status, run.report_path, run.report);
    ensure!(
        status.success()
            && report["passed"] == true
            && report["cases"].as_array().is_some_and(|c| c.len() >= 8),
        "sentence search failed: {}",
        report_path.display()
    );
    results.push(json!({"workflow":workflow,"passed":true,"report":report_path}));
    Ok(())
}
