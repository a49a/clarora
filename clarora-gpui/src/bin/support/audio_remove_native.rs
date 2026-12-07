//! Actual AppView + libmpv + isolated SQLite/SRT; not physical keyboard input.
use super::fixtures;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow =
        "音频移除确认弹框/取消/单条与批量/变更保护/附件保留/文件夹命名与当前组弹框/删除练习组";
    if !fixtures::require_macos_gui(workflow, results) {
        return Ok(());
    }
    let run = fixtures::run_native_probe(
        root,
        "native-audio-remove",
        "--audio-remove-check",
        "audio-remove-report.json",
        Duration::from_secs(45),
        |_, _, _| Ok(()),
    )?;
    ensure!(
        run.status.success()
            && run.report["passed"] == true
            && run.report["cases"].as_array().is_some_and(|c| c.len() >= 6),
        "audio remove failed: {}",
        run.report_path.display()
    );
    results.push(json!({"workflow":workflow,"passed":true,"report":run.report_path}));
    Ok(())
}
