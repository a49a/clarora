//! Hidden-window native acceptance for dual-model comparison.
use super::fixtures;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "原生双模型对比：并行请求/交错流式/单栏失败/双栏失败/取消/主回答切换与宽窄布局";
    if !fixtures::require_macos_gui(workflow, results) {
        return Ok(());
    }
    let run = fixtures::run_native_probe(
        root,
        "native-assistant-compare",
        "--assistant-compare-check",
        "assistant-compare-report.json",
        Duration::from_secs(75),
        |_, _, _| Ok(()),
    )?;
    let (status, path, report) = (run.status, run.report_path, run.report);
    let cases = report["cases"]
        .as_array()
        .context("compare cases missing")?;
    let required = [
        "isolated library starts in global assistant single-model mode",
        "comparison is explicitly enabled, persists A/B, and never auto-sends or switches models",
        "both model targets start as one shared comparison turn",
        "round one sends identical question/reference/history to two distinct authenticated targets",
        "interleaved streaming keeps each column independent while the other side is still open",
        "successful comparison persists primary content/reasoning plus comparison JSON without schema changes",
        "wide answer area renders comparison A/B side by side",
        "narrow answer area stacks comparison A above B",
        "turning comparison off restores the original single-model panel width even with comparison history",
        "choosing B as the next-turn primary persists content/reasoning, and each column saves its own Q&A card",
        "round two sends identical history and new references to both models, with selected primary B as prior context",
        "one failed column is retained with its error while the successful column is saved and usable, defaulting primary to B",
        "both columns failing keeps the question and references, shows separate errors, and writes no history",
        "cancel stops both streaming columns together, preserves partial text, and keeps question/references without saving",
        "reopening the library restores comparison history, selected primary answers, and comparison preference",
    ];
    ensure!(
        status.success()
            && report["passed"] == true
            && report["actual_appview_handlers"] == true
            && report["isolated_sqlite"] == true
            && cases.len() == required.len()
            && required.iter().all(|name| cases
                .iter()
                .any(|case| case["case"] == *name && case["passed"] == true)),
        "native assistant comparison failed: {}",
        path.display()
    );
    results.push(json!({
        "workflow": workflow,
        "passed": true,
        "checks": cases.len(),
        "report": path
    }));
    Ok(())
}
