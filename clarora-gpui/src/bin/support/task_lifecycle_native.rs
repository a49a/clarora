//! Repeatable native task acceptance, exercising the real AppView and action router.
use super::fixtures;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "原生任务边界：聊天关联/忙碌保护/切页取消/全局进度/异常恢复/迟到回答";
    if !fixtures::require_macos_gui(workflow, results) {
        return Ok(());
    }
    let run = fixtures::run_native_probe(
        root,
        "native-task-lifecycle",
        "--task-lifecycle-check",
        "task-lifecycle-report.json",
        Duration::from_secs(35),
        |_, _, _| Ok(()),
    )?;
    let (status, path, report) = (run.status, run.report_path, run.report);
    let cases = report["cases"].as_array().context("task cases missing")?;
    let required = [
        "ordinary task explicitly has no chat correlation",
        "ordinary completion preserves unrelated live chat and its output",
        "busy start keeps the active task identity",
        "page leave requests cancellation for material scope",
        "cancelled progress cannot overwrite terminal notice",
        "cancel_and_wait waits for the cancelled worker to return",
        "application scope and global progress survive navigation",
        "worker panic produces failed notice and releases foreground lane",
        "new task can commit and reopen SQLite after panic",
        "stale chat completion cannot paint or finish a newer request",
        "YouTube completion selects the video and retains the import group",
        "YouTube progress reaches the task card and clears on completion",
        "in-flight import follows the renamed target group",
        "in-flight import falls back to ungrouped after target deletion",
        "failed import keeps link, selected part and group for editing",
        "deleting a video group can remove its favorites and keeps files",
        "background Bilibili completion caches P2 and preserves the P1 bookmark",
        "fullscreen YouTube verification dialog renders and accepts Escape",
        "background Skill extraction leaves navigation, foreground tasks and study usable",
        "concurrent long-answer extraction request keeps background state",
        "background Skill extraction reaches the model while keeping the modal hidden",
        "completed background Skill extraction surfaces drafts without stealing the current page",
        "reopened background Skill drafts can be confirmed and saved",
        "pending Skill drafts survive a long StartChat request",
        "idle long StartChat opens visible source selection with validation error",
        "DismissBackground clears hidden completed Skill drafts and notice",
        "CancelBackground preserves sources and foreground work with source retrieval notice",
        "DismissBackground clears hidden cancelled Skill sources and notice",
        "verbose Skill extraction compacts summary, examples and patterns within concise limits",
        "custom Skill generation constraints persist, reach the model request and reset to defaults",
    ];
    ensure!(
        status.success()
            && report["passed"] == true
            && report["actual_appview_handlers"] == true
            && report["isolated_sqlite"] == true
            && cases.len() == required.len()
            && required.iter().all(|name| cases
                .iter()
                .any(|c| c["case"] == *name && c["passed"] == true)),
        "native task boundary failed: {}",
        path.display()
    );
    results.push(json!({"workflow":workflow,"passed":true,"checks":cases.len(),"report":path}));
    Ok(())
}
