//! Shared fixture helpers for `e2e` workflows and native GUI diagnostic runners.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

/// Resolve the sibling `clarora-gpui` binary next to the running `e2e` executable.
pub fn clarora_binary() -> Result<PathBuf> {
    let name = if cfg!(windows) {
        "clarora-gpui.exe"
    } else {
        "clarora-gpui"
    };
    let exe = std::env::current_exe()?
        .parent()
        .context("缺少可执行文件目录")?
        .join(name);
    ensure!(
        exe.is_file(),
        "需要先构建带探针特性的 clarora-gpui（例如 cargo build --locked --bins --features probes）：{}",
        exe.display()
    );
    Ok(exe)
}

/// Create an isolated run directory under `root` with a unique suffix.
pub fn make_run_dir(root: &Path, prefix: &str) -> Result<PathBuf> {
    let out = root.join(format!("{prefix}-{}", clarora_gpui::data::id()));
    fs::create_dir_all(&out)?;
    Ok(out)
}

/// Gate macOS-only GUI probes behind `debug_assertions` and `CLARORA_GUI_MEMORY_CHECK=1`.
/// Returns `true` when the probe should execute, or pushes a skipped result and returns `false`.
/// Whether a hidden native window can run in this process environment.
pub fn gui_available() -> bool {
    cfg!(debug_assertions)
        && cfg!(target_os = "macos")
        && std::env::var("CLARORA_GUI_MEMORY_CHECK").as_deref() == Ok("1")
}

pub fn require_macos_gui(workflow: &str, results: &mut Vec<Value>) -> bool {
    if gui_available() {
        return true;
    }
    results.push(json!({
        "workflow": workflow,
        "passed": true,
        "skipped": true,
        "reason": "Requires macOS graphical session and CLARORA_GUI_MEMORY_CHECK=1"
    }));
    false
}

/// Outcome of launching a hidden-window `clarora-gpui` diagnostic probe.
pub struct NativeProbeRun {
    pub status: ExitStatus,
    pub report_path: PathBuf,
    pub report: Value,
    pub elapsed: Duration,
}

/// Launch `clarora-gpui <flag> <out>`, wait with timeout via `native_diagnostic::run`,
/// and parse `<out>/<report_file>` as JSON.
pub fn run_native_probe(
    root: &Path,
    dir_prefix: &str,
    flag: &str,
    report_file: &str,
    timeout: Duration,
    configure: impl FnOnce(&mut Command, &Path, &Path) -> Result<()>,
) -> Result<NativeProbeRun> {
    let out = make_run_dir(root, dir_prefix)?;
    let exe = clarora_binary()?;
    let mut command = Command::new(&exe);
    command.arg(flag).arg(&out);
    configure(&mut command, &exe, &out)?;
    let started = Instant::now();
    let status = super::native_diagnostic::run(command, &out, timeout)?;
    let report_path = out.join(report_file);
    let report: Value = serde_json::from_slice(
        &fs::read(&report_path)
            .with_context(|| format!("原生验收缺少报告：{}", report_path.display()))?,
    )?;
    Ok(NativeProbeRun {
        status,
        report_path,
        report,
        elapsed: started.elapsed(),
    })
}

/// Append a passing evidence entry and flush the JSON evidence file under `root`.
pub fn record_evidence(
    root: &Path,
    file_name: &str,
    evidence: &mut Vec<Value>,
    case: &str,
    details: Value,
) -> Result<()> {
    evidence.push(json!({"case": case, "passed": true, "details": details}));
    fs::write(root.join(file_name), serde_json::to_vec_pretty(evidence)?)?;
    Ok(())
}

fn fixture_key_lock(key: &str) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut map = LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    map.entry(key.to_owned())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

/// Synthesize a deterministic `lavfi` media fixture with `ffmpeg`, reusing a
/// content-addressed cache across suites and repeated local runs. Always copies
/// into `dest` so mutations in one test can never affect another.
pub fn ffmpeg_fixture(args_without_output: &[&str], dest: &Path, timeout: Duration) -> Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let ext = dest
        .extension()
        .and_then(|value| value.to_str())
        .filter(|value| !value.is_empty())
        .unwrap_or("bin");
    let bypass = std::env::var("CLARORA_E2E_NO_FIXTURE_CACHE").as_deref() == Ok("1");
    if bypass {
        let ffmpeg = clarora_gpui::process::tool("ffmpeg")?;
        let mut full_args: Vec<String> = args_without_output
            .iter()
            .map(|arg| (*arg).to_owned())
            .collect();
        full_args.push(dest.to_string_lossy().into_owned());
        clarora_gpui::process::run(
            &ffmpeg,
            &full_args,
            &clarora_gpui::process::cancel_token(),
            timeout,
        )?;
        return Ok(());
    }
    let cache_dir = std::env::var_os("CLARORA_E2E_FIXTURE_CACHE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("clarora-e2e-ffmpeg-cache-v1"));
    fs::create_dir_all(&cache_dir)?;

    let mut hasher = Sha256::new();
    hasher.update(b"clarora-ffmpeg-fixture-v1\0");
    hasher.update(ext.as_bytes());
    hasher.update(b"\0");
    for arg in args_without_output {
        hasher.update(arg.as_bytes());
        hasher.update(b"\0");
    }
    let hash = hex::encode(hasher.finalize());
    let key = format!("{}.{ext}", &hash[..24]);
    let cached = cache_dir.join(&key);

    if cached.metadata().is_ok_and(|meta| meta.len() > 0) {
        fs::copy(&cached, dest)?;
        return Ok(());
    }

    let guard_lock = fixture_key_lock(&key);
    let _guard = guard_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if cached.metadata().is_ok_and(|meta| meta.len() > 0) {
        fs::copy(&cached, dest)?;
        return Ok(());
    }

    let tmp = cache_dir.join(format!(
        "{}.{}.{}.tmp.{ext}",
        &hash[..24],
        std::process::id(),
        clarora_gpui::data::id()
    ));
    let ffmpeg = clarora_gpui::process::tool("ffmpeg")?;
    let mut full_args: Vec<String> = args_without_output
        .iter()
        .map(|arg| (*arg).to_owned())
        .collect();
    full_args.push(tmp.to_string_lossy().into_owned());
    let run_result = clarora_gpui::process::run(
        &ffmpeg,
        &full_args,
        &clarora_gpui::process::cancel_token(),
        timeout,
    );
    if let Err(error) = run_result {
        let _ = fs::remove_file(&tmp);
        return Err(error);
    }
    ensure!(
        tmp.metadata().is_ok_and(|meta| meta.len() > 0),
        "ffmpeg synthesized empty fixture: {}",
        tmp.display()
    );
    if let Err(error) = fs::rename(&tmp, &cached) {
        let _ = fs::remove_file(&tmp);
        if !cached.metadata().is_ok_and(|meta| meta.len() > 0) {
            return Err(error).with_context(|| format!("缓存测试夹具失败：{}", cached.display()));
        }
    }
    fs::copy(&cached, dest)?;
    Ok(())
}
