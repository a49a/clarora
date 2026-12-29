//! Hidden-window native E2E for audio sense-group confirmation, generation,
//! range playback policies and menu/keyboard lifecycle.
use super::fixtures;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "按意群分段精听：对话框、真实生成、原生范围/策略、快捷键与删除";
    if !fixtures::require_macos_gui(workflow, results) {
        return Ok(());
    }
    let run = fixtures::run_native_probe(
        root,
        "native-audio-sense-groups",
        "--audio-sense-groups-check",
        "audio-sense-groups-report.json",
        Duration::from_secs(120),
        |_, _, _| Ok(()),
    )?;
    let (status, report_path, report) = (run.status, run.report_path, run.report);
    let cases = report["cases"]
        .as_array()
        .context("缺失按意群精听原生案例")?;
    let expected = [
        "entry opens confirmation dialog without creating a job or playing",
        "cancelling dialog keeps ordinary playback and no job",
        "alternate mode option opens confirmation in same dialog",
        "invalid proposal failure preserves reason in task notice and status",
        "confirm action starts background generation task",
        "native HTTP generation commits two anchored segments, notification and no autoplay",
        "entering practice saves and suspends A/B preference",
        "practice opens loaded paused at first saved segment",
        "Play starts the loaded range without reloading",
        "Play pauses within the current segment",
        "Play resumes without reloading or rewinding",
        "native end with Stop pauses at segment end and checkpoints segment start",
        "Play after Stop reloads from the saved segment start",
        "next segment loads its own range and keeps playing intent",
        "next segment is disabled/no-op on the last segment",
        "Loop policy reloads the current segment at its native end",
        "Advance pauses after the last segment without wrapping",
        "left arrow selects previous segment and persists paused intent",
        "Advance crosses segment boundary automatically while playing",
        "Advance pauses after last segment without audio switch",
        "exit restores paused full-track playback, A/B and ordinary position",
        "re-enter resumes segment and position from saved progress",
        "blind listening exits active practice before hiding subtitles",
        "re-enter after blind resumes the saved segment",
        "audio switch via Cmd/Ctrl+Right exits practice, flushes progress and isolates same-path IDs",
        "switch back restores audio A saved result",
        "audio A re-entry kept saved sense progress after same-path switch",
        "delete sense groups opens confirmation while keeping result",
        "cancelling delete keeps the saved sense groups",
        "confirmed delete removes sense result, progress and job marker",
    ];
    let report_ok = status.success()
        && report["passed"] == true
        && report["real_libmpv"] == true
        && report["hidden_native_window"] == true
        && cases.iter().all(|case| case["passed"] == true)
        && expected
            .iter()
            .all(|name| cases.iter().any(|case| case["case"] == *name));
    ensure!(
        report_ok,
        "按意群分段精听原生验收失败：{}（报告：{}，错误：{}）",
        cases.len(),
        report_path.display(),
        report["error"]
    );
    results.push(json!({
        "workflow": workflow,
        "passed": true,
        "report": report_path,
        "cases": cases.len(),
        "limitations": "hidden window without physical keyboard/pointer; dark/light and Zh/Es layout screenshots are not automated here"
    }));
    Ok(())
}
