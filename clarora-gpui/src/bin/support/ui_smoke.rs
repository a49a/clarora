//! Hidden-window native UI smoke. Windows CI runs this without macOS-only pointer probes.
use super::*;

pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "原生窗口冒烟 → 核心页面导航 / 助手开关";
    if !cfg!(debug_assertions) || !cfg!(any(target_os = "macos", target_os = "windows")) {
        results.push(json!({"workflow":workflow,"passed":true,"skipped":true,"reason":"Requires a debug desktop graphical session"}));
        return Ok(());
    }
    let run = fixtures::run_native_probe(
        root,
        "native-ui-smoke",
        "--ui-smoke-check",
        "ui-smoke-report.json",
        Duration::from_secs(90),
        |command, _, out| {
            command.arg("--data-dir").arg(out.join("library"));
            Ok(())
        },
    )?;
    ensure!(
        run.status.success()
            && run.report["passed"] == true
            && run.report["actual_window"] == true
            && run.report["cases"]
                .as_array()
                .is_some_and(|cases| cases.len() >= 9),
        "原生窗口冒烟失败：{}",
        run.report_path.display()
    );
    results.push(json!({
        "workflow": workflow,
        "passed": true,
        "report": run.report_path,
        "seconds": run.elapsed.as_secs_f64()
    }));
    Ok(())
}

pub fn run_skill_ui(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "原生 Skill 界面验收 → 命中预览 / 定位 / 规则与优化对比";
    if !cfg!(debug_assertions) || !cfg!(any(target_os = "macos", target_os = "windows")) {
        results.push(json!({"workflow":workflow,"passed":true,"skipped":true,"reason":"Requires a debug desktop graphical session"}));
        return Ok(());
    }
    let run = fixtures::run_native_probe(
        root,
        "native-skill-ui",
        "--skill-ui-check",
        "skill-ui-report.json",
        Duration::from_secs(90),
        |command, _, out| {
            command.arg("--data-dir").arg(out.join("library"));
            Ok(())
        },
    )?;
    ensure!(
        run.status.success()
            && run.report["passed"] == true
            && run.report["actual_window"] == true
            && run.report["cases"]
                .as_array()
                .is_some_and(|cases| cases.len() >= 11),
        "原生 Skill 界面验收失败：{}",
        run.report_path.display()
    );
    results.push(json!({
        "workflow": workflow,
        "passed": true,
        "report": run.report_path,
        "seconds": run.elapsed.as_secs_f64()
    }));
    Ok(())
}

pub fn run_focus_calendar_dst(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "专注日历 DST 23/25 小时原生界面夹具";
    if !cfg!(debug_assertions)
        || !cfg!(any(target_os = "macos", target_os = "windows"))
        || cfg!(target_os = "windows")
    {
        results.push(json!({
            "workflow": workflow,
            "passed": true,
            "skipped": true,
            "reason": "Requires a Unix debug desktop session with TZ fixture support"
        }));
        return Ok(());
    }
    for (mode, now) in [("spring", "1772985600000"), ("fall", "1793552400000")] {
        let run = fixtures::run_native_probe(
            root,
            &format!("native-focus-calendar-dst-{mode}"),
            "--ui-smoke-check",
            "ui-smoke-report.json",
            Duration::from_secs(90),
            move |command, _, out| {
                command
                    .env("TZ", "America/New_York")
                    .env("CLARORA_UI_SMOKE_NOW_MS", now)
                    .env("CLARORA_UI_SMOKE_DST", mode);
                command.arg("--data-dir").arg(out.join("library"));
                Ok(())
            },
        )?;
        ensure!(
            run.status.success()
                && run.report["passed"] == true
                && run.report["actual_window"] == true
                && run.report["cases"]
                    .as_array()
                    .is_some_and(|cases| !cases.is_empty()),
            "专注日历 DST 原生界面夹具失败（{mode}）：{}",
            run.report_path.display()
        );
        results.push(json!({
            "workflow": format!("{workflow} · {mode}"),
            "passed": true,
            "report": run.report_path,
            "seconds": run.elapsed.as_secs_f64()
        }));
    }
    Ok(())
}

pub fn run_focus_calendar_night(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "专注日历夜间当前时间线固定时钟原生回归";
    if !cfg!(debug_assertions)
        || !cfg!(any(target_os = "macos", target_os = "windows"))
        || cfg!(target_os = "windows")
    {
        results.push(json!({
            "workflow": workflow,
            "passed": true,
            "skipped": true,
            "reason": "Requires a Unix debug desktop session with TZ fixture support"
        }));
        return Ok(());
    }
    for (label, now) in [("00:30", "1797525000000"), ("03:45", "1797536700000")] {
        let run = fixtures::run_native_probe(
            root,
            &format!("native-focus-calendar-night-{}", label.replace(':', "")),
            "--ui-smoke-check",
            "ui-smoke-report.json",
            Duration::from_secs(90),
            move |command, _, out| {
                command
                    .env("TZ", "Asia/Shanghai")
                    .env("CLARORA_UI_SMOKE_NOW_MS", now);
                command.arg("--data-dir").arg(out.join("library"));
                Ok(())
            },
        )?;
        ensure!(
            run.status.success()
                && run.report["passed"] == true
                && run.report["actual_window"] == true
                && run.report["cases"]
                    .as_array()
                    .is_some_and(|cases| cases.len() >= 49),
            "专注日历夜间固定时钟原生回归失败（{label}）：{}",
            run.report_path.display()
        );
        results.push(json!({
            "workflow": format!("{workflow} · {label}"),
            "passed": true,
            "report": run.report_path,
            "seconds": run.elapsed.as_secs_f64()
        }));
    }
    Ok(())
}

pub fn run_focus_calendar_boundary(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "专注日历学习日边界固定时钟原生回归";
    if !cfg!(debug_assertions)
        || !cfg!(any(target_os = "macos", target_os = "windows"))
        || cfg!(target_os = "windows")
    {
        results.push(json!({
            "workflow": workflow,
            "passed": true,
            "skipped": true,
            "reason": "Requires a Unix debug desktop session with TZ fixture support"
        }));
        return Ok(());
    }
    for (label, now) in [
        ("04:00", "1797537600000"),
        ("04:05", "1797537900000"),
        ("04:15", "1797538500000"),
        ("04:30", "1797539400000"),
    ] {
        let run = fixtures::run_native_probe(
            root,
            &format!("native-focus-calendar-boundary-{}", label.replace(':', "")),
            "--ui-smoke-check",
            "ui-smoke-report.json",
            Duration::from_secs(90),
            move |command, _, out| {
                command
                    .env("TZ", "Asia/Shanghai")
                    .env("CLARORA_UI_SMOKE_NOW_MS", now);
                command.arg("--data-dir").arg(out.join("library"));
                Ok(())
            },
        )?;
        ensure!(
            run.status.success()
                && run.report["passed"] == true
                && run.report["actual_window"] == true
                && run.report["cases"]
                    .as_array()
                    .is_some_and(|cases| cases.len() >= 49),
            "专注日历学习日边界固定时钟原生回归失败（{label}）：{}",
            run.report_path.display()
        );
        results.push(json!({
            "workflow": format!("{workflow} · {label}"),
            "passed": true,
            "report": run.report_path,
            "seconds": run.elapsed.as_secs_f64()
        }));
    }
    Ok(())
}
