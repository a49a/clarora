//! Synthetic long conversation, actual native editor/layout and isolated draft persistence.
use super::fixtures;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "AI助手长对话输入/绘制延迟与中文粘贴/复制/草稿保存";
    if !fixtures::require_macos_gui(workflow, results) {
        return Ok(());
    }
    let run = fixtures::run_native_probe(
        root,
        "native-assistant-latency",
        "--assistant-latency-check",
        "assistant-latency-report.json",
        Duration::from_secs(180),
        |command, _, _| {
            command.env(
                "CLARORA_ASSISTANT_LATENCY_REQUIRE_CACHED",
                std::env::var("CLARORA_ASSISTANT_LATENCY_REQUIRE_CACHED")
                    .unwrap_or_else(|_| "1".into()),
            );
            Ok(())
        },
    )?;
    let (status, path, report) = (run.status, run.report_path, run.report);
    ensure!(
        status.success()
            && report["passed"] == true
            && report["cases"].as_array().is_some_and(|c| c.len() >= 6),
        "assistant latency diagnostic failed: {}",
        path.display()
    );
    results.push(json!({"workflow":workflow,"passed":true,"report":path,"typing_total_us":report["typing_total_us"]}));
    Ok(())
}
