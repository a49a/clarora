//! Run the hidden-window A/B text marker drag diagnostic and verify its report.
use super::fixtures;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "音频字幕 A/B 拖动与本篇重点句复习";
    if !fixtures::require_macos_gui(workflow, results) {
        return Ok(());
    }
    let run = fixtures::run_native_probe(
        root,
        "native-audio-boundary",
        "--audio-boundary-check",
        "audio-boundary-report.json",
        Duration::from_secs(60),
        |_, _, _| Ok(()),
    )?;
    let (status, report_path, report) = (run.status, run.report_path, run.report);
    ensure!(
        status.success()
            && report["passed"] == true
            && report["cases"].as_array().is_some_and(|cases| {
                [
                    "audio subtitle A/B vertical markers drag both boundaries without selecting text",
                    "audio learning plays saved A/B clips in order and returns to the full track",
                    "audio clip saves the default active-sentence range without dragging A/B",
                    "audio saved-clip word right-click still opens management dialog",
                    "opening the assistant in audio learning attaches the full transcript without a previous blank draft",
                ]
                .iter()
                .all(|name| cases.iter().any(|case| case["case"] == *name))
            }),
        "audio A/B drag or saved-clip review failed: {}",
        report_path.display()
    );
    results.push(json!({"workflow":workflow,"passed":true,"report":report_path}));
    Ok(())
}
