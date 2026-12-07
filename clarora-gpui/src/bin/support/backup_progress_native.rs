//! Run the actual hidden native AppView against isolated loopback backup fixtures.
use super::fixtures;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow =
        "原生后台云备份与同步：跨模块进度/确认前不满100%/取消与失败/草稿保留/同步开关及保留策略";
    if !fixtures::require_macos_gui(workflow, results) {
        return Ok(());
    }
    let run = fixtures::run_native_probe(
        root,
        "native-backup-progress",
        "--backup-progress-check",
        "backup-progress-ui-report.json",
        Duration::from_secs(60),
        |command, _, out| {
            command.arg("--data-dir").arg(out.join("library"));
            Ok(())
        },
    )?;
    let (status, report_path, report) = (run.status, run.report_path, run.report);
    let started_secs = run.elapsed.as_secs_f64();
    ensure!(
        status.success() && report["passed"] == true,
        "后台备份原生验收失败，详见 {}",
        report_path.display()
    );
    ensure!(
        report["cases"]
            .as_array()
            .is_some_and(|cases| cases.len() >= 13),
        "后台备份原生验收未覆盖全部步骤"
    );
    results.push(
        json!({"workflow":workflow,"passed":true,"report":report_path,"seconds":started_secs}),
    );
    Ok(())
}
