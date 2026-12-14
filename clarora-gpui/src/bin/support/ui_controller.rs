//! Launch the actual debug application against isolated SQLite fixtures.
use super::fixtures;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

/// Flashcard keys run independently from video timing and external services.
pub fn flashcard(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "闪卡空格翻面/R 重播范围/文字焦点/笔记输入隔离与随便学学";
    if !fixtures::require_macos_gui(workflow, results) {
        return Ok(());
    }
    let run = fixtures::run_native_probe(
        root,
        "native-flashcard-keys",
        "--ui-controller-check",
        "flashcard-shortcut-report.json",
        Duration::from_secs(45),
        |command, _, _| {
            command.env("CLARORA_FLASHCARD_KEYS_CHECK", "1");
            Ok(())
        },
    )?;
    let out = run
        .report_path
        .parent()
        .context("flashcard report parent")?;
    let controller: Value =
        serde_json::from_slice(&fs::read(out.join("ui-controller-report.json"))?)?;
    ensure!(
        run.status.success()
            && controller["passed"] == true
            && run.report["passed"] == true
            && run.report["cases"]
                .as_array()
                .is_some_and(|c| c.len() >= 15),
        "flashcard key diagnostic failed: {}",
        out.display()
    );
    results.push(json!({"workflow":workflow,"passed":true,"report":run.report_path,"controller":out.join("ui-controller-report.json")}));
    Ok(())
}

/// Dedicated settings acceptance avoids depending on unrelated video seek timing.
pub fn chatgpt(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "ChatGPT会员设置原生布局/登录取消/切页";
    if !fixtures::require_macos_gui(workflow, results) {
        return Ok(());
    }
    let run = fixtures::run_native_probe(
        root,
        "native-chatgpt-settings",
        "--ui-controller-check",
        "ui-controller-report.json",
        Duration::from_secs(30),
        |command, _, _| {
            command.env("CLARORA_CHATGPT_SETTINGS_CHECK", "1");
            Ok(())
        },
    )?;
    let out = run.report_path.parent().context("chatgpt report parent")?;
    let layouts: Value =
        serde_json::from_slice(&fs::read(out.join("chatgpt-settings-layouts.json"))?)?;
    ensure!(
        run.status.success()
            && run.report["passed"] == true
            && layouts["passed"] == true
            && layouts["layouts"].as_array().is_some_and(|v| v.len() == 42
                && [
                    "pending-registration",
                    "exchange-forbidden",
                    "legacy-keychain"
                ]
                .iter()
                .all(|name| v.iter().any(|r| r["case"] == *name))),
        "ChatGPT settings diagnostic failed: {}",
        out.display()
    );
    results.push(json!({"workflow":workflow,"passed":true,"report":run.report_path,"layouts":out.join("chatgpt-settings-layouts.json")}));
    Ok(())
}

pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "原生AppView资料/聊天/视频进度 → 快速切材料与栏目 → 关闭与全局退出保存";
    if !fixtures::require_macos_gui(workflow, results) {
        return Ok(());
    }
    let executable = fixtures::clarora_binary()?;
    let mut checks = vec![];
    for (name, flag) in [
        ("window-close", "--ui-controller-check"),
        ("global-quit", "--ui-controller-quit-check"),
    ] {
        let out = root
            .join("native-ui")
            .join(format!("{name}-{}", clarora_gpui::data::id()));
        fs::create_dir_all(&out)?;
        let report_path = out.join("ui-controller-report.json");
        if report_path.exists() {
            fs::remove_file(&report_path)?;
        }
        let mut command = Command::new(&executable);
        command
            .arg(flag)
            .arg(&out)
            .arg("--data-dir")
            .arg(out.join("library"));
        let started = Instant::now();
        let status = super::native_diagnostic::run(command, &out, Duration::from_secs(150))?;
        let report: Value = serde_json::from_slice(
            &fs::read(&report_path)
                .with_context(|| format!("原生协调验收缺少报告：{}", out.display()))?,
        )?;
        ensure!(
            status.success() && report["passed"] == true,
            "原生协调验收失败：{}，详见{}",
            name,
            report_path.display()
        );
        let flashcard: Value =
            serde_json::from_slice(&fs::read(out.join("flashcard-shortcut-report.json"))?)?;
        ensure!(
            flashcard["passed"] == true
                && flashcard["cases"].as_array().is_some_and(|c| c.len() >= 15),
            "flashcard keys missing from native UI controller acceptance"
        );
        let chatgpt_layouts: Value =
            serde_json::from_slice(&fs::read(out.join("chatgpt-settings-layouts.json"))?)?;
        ensure!(
            chatgpt_layouts["passed"] == true
                && chatgpt_layouts["layouts"]
                    .as_array()
                    .is_some_and(|v| v.len() == 42
                        && [
                            "pending-registration",
                            "exchange-forbidden",
                            "legacy-keychain"
                        ]
                        .iter()
                        .all(|name| v.iter().any(|r| r["case"] == *name))),
            "ChatGPT settings layouts missing or failed"
        );
        let video_report_path = out.join("video-resume-report.json");
        let video_report: Value = serde_json::from_slice(&fs::read(&video_report_path)?)?;
        ensure!(
            video_report["passed"] == true
                && video_report["cases"].as_array().is_some_and(|cases| {
                    cases.len() >= 8
                        && cases
                            .iter()
                            .any(|case| case["case"] == "全屏助手鼠标选区退格删除且视频保持暂停")
                }),
            "视频切页进度验收未完成：{}",
            video_report_path.display()
        );
        checks.push(json!({"case":name,"passed":true,"report":report_path,"video_resume_report":video_report_path,"seconds":started.elapsed().as_secs_f64()}));
    }
    results.push(json!({"workflow":workflow,"passed":true,"checks":checks}));
    Ok(())
}
