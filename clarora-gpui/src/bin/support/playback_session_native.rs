//! Dedicated AppView acceptance, independent of the older video-resume probe.
use super::fixtures;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, time::Duration};

pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "原生共享播放会话：音视频/同源闪卡移交、偏好与位置恢复、迟到请求隔离";
    if !fixtures::require_macos_gui(workflow, results) {
        return Ok(());
    }
    let run = fixtures::run_native_probe(
        root,
        "native-playback-session",
        "--playback-session-check",
        "playback-session-native-report.json",
        Duration::from_secs(90),
        |_, exe, out| {
            fs::write(
                out.join("invocation.json"),
                serde_json::to_vec_pretty(&json!({
                    "executable": exe,
                    "sha256": hex::encode(Sha256::digest(fs::read(exe)?)),
                    "args": ["--playback-session-check", out],
                    "environment": {"CLARORA_GUI_MEMORY_CHECK": "1"},
                    "replay": "CLARORA_GUI_MEMORY_CHECK=1 cargo run --manifest-path clarora-gpui/Cargo.toml --locked --bin e2e -- <new-evidence-directory> --playback-session-native-only",
                    "uses_isolated_fixture": true,
                    "physical_audio_verified": false
                }))?,
            )?;
            Ok(())
        },
    )?;
    let (status, path, report) = (run.status, run.report_path, run.report);
    let elapsed_secs = run.elapsed.as_secs_f64();
    ensure!(
        status.success(),
        "native playback session failed: {}",
        path.display()
    );
    let checks = validate_report(&report, &path)?;
    results.push(json!({"workflow":workflow,"passed":true,"checks":checks,
        "report":path,"seconds":elapsed_secs}));
    Ok(())
}

pub(super) fn validate_report(report: &Value, path: &Path) -> Result<usize> {
    let cases = report["cases"]
        .as_array()
        .context("missing native playback session cases")?;
    let required = [
        "sleep timer follows cross-group loop and wrap",
        "legacy SQLite audio preference loads through AppView",
        "audio triple sentence belongs only to audio owner",
        "audio paused sentence seek preserves its own position",
        "same-source audio to video releases old request and saves audio bookmark",
        "inactive audio seek and reset leave native video request intact",
        "video triple preference and paused position remain independent",
        "same-source card claims its own owner and saved range",
        "preloaded card swap claims a new session and clears old policy",
        "preloaded card native playback stops at its own clip endpoint",
        "no-media card releases shared owner native request and cached snapshot",
        "returning video restores its bookmark beyond old card endpoint",
        "same-owner same-source reopen rejects archived native snapshot",
        "video track-loop preference selects typed policy through Action",
        "leaving video preserves track-loop preference while releasing active policy",
        "returning video restores track-loop preference without an old sentence request",
        "late PartVideo result caches without replacing a newer same-source session",
        "returning audio restores its own paused position mode and first play",
        "real SQLite reopen preserves independent page preferences and bookmarks",
        "shared native audio request finishes final cue exactly three times",
        "background import owns a separate session and preserves learning preferences",
        "background playback does not overwrite audio or video bookmarks",
        "leaving background releases owner loop preloader and native playback",
        "sleep timer stops native video and preserves track policy",
        "shared sleep timer survives a video to audio switch and stops native audio",
        "podcast preview restores paused audio at its unsaved seek",
        "empty group drops late podcast resolution",
        "video preview rejects stale saves and restores the local file paused",
        "sentence star tracks the full card independently of overlapping clips",
    ];
    ensure!(
        report["passed"] == true
            && report["actual_appview_handlers"] == true
            && report["actual_libmpv"] == true
            && report["isolated_sqlite"] == true
            && cases.len() >= required.len()
            && required
                .iter()
                .all(|name| cases.iter().any(|case| case["case"] == *name))
            && cases.iter().all(|case| case["passed"] == true),
        "native playback session failed: {}",
        path.display()
    );
    Ok(cases.len())
}
