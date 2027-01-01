//! Hidden inactive AppView + real AppKit presentation flags and SQLite.
use super::fixtures;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "电脑专注：原生选项、全局快捷键、失活恢复、计时与关闭保护";
    if !fixtures::require_macos_gui(workflow, results) {
        return Ok(());
    }
    let run = fixtures::run_native_probe(
        root,
        "native-focus-mode",
        "--focus-mode-check",
        "focus-mode-report.json",
        Duration::from_secs(45),
        |command, _, out| {
            command
                .arg("--data-dir")
                .arg(out.join("library"))
                .env("CLARORA_FOCUS_DIAGNOSTIC_INACTIVE", "1");
            Ok(())
        },
    )?;
    let cases = run.report["cases"]
        .as_array()
        .context("missing native focus cases")?;
    let required_cases = [
        "feedback close stays away from the header and does not open the learning assistant",
        "ordinary focus renders a direct distraction button and persists one click",
        "active computer focus renders clickable note and distraction controls and persists both",
        "AppKit deactivation releases restrictions and pauses the timer",
        "occupied global shortcut leaves the desktop and ordinary timer usable",
        "late shortcut event cannot affect the next focus session",
        "Carbon shortcut bypasses the button countdown and saves the paused timer",
        "failed pause save still releases restrictions and unregisters the shortcut",
    ];
    ensure!(
        run.report["passed"] == true
            && cases.iter().all(|case| case["passed"] == true)
            && required_cases
                .iter()
                .all(|name| cases.iter().any(|case| case["case"] == *name)),
        "native focus failed: {}",
        run.report_path.display()
    );
    results.push(
        json!({"workflow":workflow,"passed":true,"cases":cases.len(),"report":run.report_path}),
    );
    Ok(())
}
