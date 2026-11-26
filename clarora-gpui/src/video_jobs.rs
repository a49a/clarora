//! A serial video subtitle queue independent of the foreground player and task slot.
use crate::{
    bilibili::Series,
    data::Library,
    process::{self, Cancel},
    subtitles::Cue,
    video_source, video_subtitles,
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::sync::atomic::AtomicBool;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, TryLockError, atomic::Ordering, mpsc},
    time::Duration,
};

type Cell = Arc<Mutex<Option<PathBuf>>>;
/// One completed item in a multi-link video import.
#[derive(Clone, Debug)]
pub struct DownloadedVideo {
    pub path: PathBuf,
    pub series: Option<Series>,
    pub origin: Option<video_source::Origin>,
}
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub enum Mode {
    English,
    Chinese,
}
#[derive(Clone, Default)]
pub struct Downloads(Arc<Mutex<BTreeMap<(String, usize), Cell>>>);
fn playable(path: &Path) -> bool {
    path.is_file() && std::fs::metadata(path).is_ok_and(|m| m.len() > 0)
}
fn trusted_cached(series: &Series, index: usize, path: &Path) -> Option<bool> {
    let origin = crate::video_source::Origin::from_bilibili_series(series, index).ok()?;
    Some(crate::video_source::media_matches_origin(path, &origin))
}

impl Downloads {
    fn cell(&self, series: &Series, index: usize) -> Cell {
        self.0
            .lock()
            .unwrap()
            .entry((series.base.clone(), index))
            .or_default()
            .clone()
    }
    /// Nonblocking: called on the UI thread before starting any download work.
    pub fn cached(&self, series: &Series, index: usize) -> Option<PathBuf> {
        if let Some(path) = series.cached(index) {
            if trusted_cached(series, index, &path)? {
                return Some(path);
            }
            return None;
        }
        self.cell(series, index)
            .try_lock()
            .ok()
            .and_then(|g| g.clone())
            .filter(|p| playable(p) && trusted_cached(series, index, p).unwrap_or(false))
    }
    pub fn obtain(
        &self,
        lib: &Library,
        series: &Series,
        index: usize,
        cancel: &Cancel,
    ) -> Result<PathBuf> {
        self.obtain_with_library(lib, series, index, cancel, || {
            process::download(&lib.root, &series.url(index)?, cancel)
        })
    }
    /// Same coordinated download and cache installation, with an injectable transport for E2E.
    pub fn obtain_with_library(
        &self,
        lib: &Library,
        series: &Series,
        index: usize,
        cancel: &Cancel,
        fetch: impl FnOnce() -> Result<PathBuf>,
    ) -> Result<PathBuf> {
        let path = self.obtain_with(series, index, cancel, || {
            let path = fetch()?;
            let target = crate::bilibili::source_path(lib, &series.url(index)?)?;
            if series.parts[index].path.as_ref() == Some(&target) && path != target {
                ensure!(!cancel.load(Ordering::SeqCst), "已取消");
                ensure!(playable(&path), "下载结果为空或不存在");
                std::fs::create_dir_all(target.parent().context("视频缓存路径无效")?)?;
                // process::download and this cache are on the same library filesystem.
                std::fs::rename(&path, &target).context("无法安装重新下载的视频缓存")?;
                Ok(target)
            } else {
                Ok(path)
            }
        })?;
        if let Ok(origin) = crate::video_source::Origin::from_bilibili_series(series, index)
            && crate::bilibili::source_identity(&path).is_some_and(|key| key == origin.source_key())
        {
            crate::video_source::stamp_path(&path, &origin);
        }
        Ok(path)
    }
    /// The fetch callback supports real filesystem/concurrency E2E without external downloads.
    pub fn obtain_with(
        &self,
        series: &Series,
        index: usize,
        cancel: &Cancel,
        fetch: impl FnOnce() -> Result<PathBuf>,
    ) -> Result<PathBuf> {
        ensure!(index < series.parts.len(), "分P不存在");
        let cell = self.cell(series, index);
        let mut cached = loop {
            ensure!(!cancel.load(Ordering::SeqCst), "已取消");
            match cell.try_lock() {
                Ok(g) => break g,
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(40)),
                Err(e) => anyhow::bail!("分P下载任务异常：{e}"),
            }
        };
        if let Some(path) = cached
            .as_ref()
            .filter(|p| playable(p) && trusted_cached(series, index, p).unwrap_or(false))
            .cloned()
            .or_else(|| {
                series
                    .cached(index)
                    .filter(|path| trusted_cached(series, index, path).unwrap_or(false))
            })
        {
            *cached = Some(path.clone());
            return Ok(path);
        }
        let path = fetch()?;
        ensure!(playable(&path), "下载结果为空或不存在");
        *cached = Some(path.clone());
        Ok(path)
    }
}
#[derive(Clone)]
pub struct Plan {
    pub source_id: String,
    pub series: Option<Series>,
    pub paths: Vec<(usize, String, Option<PathBuf>)>,
    pub skip_existing: bool,
    pub mode: Mode,
    pub model: Option<String>,
}
impl Plan {
    pub fn all(source_id: String, series: Series) -> Self {
        let paths = series
            .parts
            .iter()
            .enumerate()
            .map(|(i, p)| (i, p.title.clone(), p.path.clone()))
            .collect();
        Self {
            source_id,
            series: Some(series),
            paths,
            skip_existing: true,
            mode: Mode::English,
            model: None,
        }
    }
    pub fn translate_all(source_id: String, series: Series) -> Self {
        let mut plan = Self::all(source_id, series);
        plan.mode = Mode::Chinese;
        plan
    }
    pub fn current(source_id: String, path: PathBuf) -> Self {
        let label = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        Self {
            source_id,
            series: None,
            paths: vec![(0, label, Some(path))],
            skip_existing: false,
            mode: Mode::English,
            model: None,
        }
    }
}
#[derive(Debug, Serialize)]
pub struct Report {
    pub mode: Mode,
    pub total: usize,
    pub generated: usize,
    pub translated: usize,
    pub skipped: usize,
    pub failed: Vec<(String, String)>,
    pub cancelled: bool,
}
pub enum Event {
    Progress(String),
    Downloaded {
        source_id: String,
        index: usize,
        path: PathBuf,
    },
    Ready {
        source_id: String,
        path: PathBuf,
        subtitle: String,
        cues: Vec<Cue>,
    },
    Finished(Report),
}
pub struct Job {
    pub mode: Mode,
    pub done: Arc<AtomicBool>,
    pub source_id: String,
    pub cancel: Cancel,
    pub events: mpsc::Receiver<Event>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}
impl Job {
    pub fn start(lib: Library, plan: Plan, downloads: Downloads) -> Self {
        let (tx, events) = mpsc::channel();
        let cancel = process::cancel_token();
        let token = cancel.clone();
        let source_id = plan.source_id.clone();
        let mode = plan.mode;
        let done = Arc::new(AtomicBool::new(false));
        let completion = done.clone();
        std::thread::spawn(move || {
            struct Finished(Arc<AtomicBool>);
            impl Drop for Finished {
                fn drop(&mut self) {
                    self.0.store(true, Ordering::SeqCst);
                }
            }
            let _finished = Finished(completion);
            let mut report = Report {
                mode,
                total: plan.paths.len(),
                generated: 0,
                translated: 0,
                skipped: 0,
                failed: vec![],
                cancelled: false,
            };
            for (done, (index, title, input)) in plan.paths.iter().enumerate() {
                if token.load(Ordering::SeqCst) {
                    break;
                }
                let label = if plan.series.is_some() {
                    format!("P{} · {title}", index + 1)
                } else {
                    title.clone()
                };
                let progress = |stage: &str| {
                    let _ = tx.send(Event::Progress(format!(
                        "已处理 {done}/{} · {label}\n{stage}",
                        report.total
                    )));
                };
                progress(if mode == Mode::Chinese {
                    "正在检查已有字幕；已有中文会跳过，不下载视频或重新识别"
                } else {
                    "正在准备视频，未下载的分P会先下载"
                });
                let result = (|| -> Result<bool> {
                    if mode == Mode::Chinese {
                        let path = translation_path(
                            &lib,
                            plan.series.as_ref(),
                            *index,
                            input.as_deref(),
                            &downloads,
                        )?;
                        let translated = video_subtitles::translate_cached_with_progress(
                            &lib, &path, &token, progress,
                        )?;
                        if let Some((subtitle, cues)) = translated {
                            let _ = tx.send(Event::Ready {
                                source_id: plan.source_id.clone(),
                                path,
                                subtitle,
                                cues,
                            });
                            return Ok(true);
                        }
                        progress("已有中文字幕，跳过本P");
                        return Ok(false);
                    }
                    let path = if let Some(series) = &plan.series {
                        let p = downloads.obtain(&lib, series, *index, &token)?;
                        let _ = tx.send(Event::Downloaded {
                            source_id: plan.source_id.clone(),
                            index: *index,
                            path: p.clone(),
                        });
                        p
                    } else {
                        input.clone().context("视频路径不存在")?
                    };
                    ensure!(!token.load(Ordering::SeqCst), "已取消");
                    if plan.skip_existing {
                        let existing = video_subtitles::load(&lib, &path)?;
                        if !existing.is_empty() {
                            progress("已有字幕，跳过");
                            return Ok(false);
                        }
                    }
                    let (subtitle, cues) = video_subtitles::generate_with_progress_model(
                        &lib,
                        &path,
                        &token,
                        plan.model.as_deref(),
                        progress,
                    )?;
                    let _ = tx.send(Event::Ready {
                        source_id: plan.source_id.clone(),
                        path,
                        subtitle,
                        cues,
                    });
                    Ok(true)
                })();
                match result {
                    Ok(true) if mode == Mode::Chinese => report.translated += 1,
                    Ok(true) => report.generated += 1,
                    Ok(false) => report.skipped += 1,
                    Err(_) if token.load(Ordering::SeqCst) => break,
                    Err(e) => report.failed.push((label, format!("{e:#}"))),
                }
            }
            report.cancelled = token.load(Ordering::SeqCst);
            let _ = tx.send(Event::Finished(report));
        });
        Self {
            mode,
            source_id,
            cancel,
            events,
            done,
        }
    }
}

/// Translation needs subtitle identity, not playable media. Restored Bilibili
/// cache slots remain addressable while the actual video file is absent.
fn translation_path(
    lib: &Library,
    series: Option<&Series>,
    index: usize,
    input: Option<&Path>,
    downloads: &Downloads,
) -> Result<PathBuf> {
    let mut candidates = vec![];
    if let Some(input) = input {
        candidates.push(input.to_path_buf());
    }
    if let Some(series) = series {
        if let Some(path) = downloads.cached(series, index) {
            candidates.push(path);
        }
        candidates.push(crate::bilibili::source_path(lib, &series.url(index)?)?);
    }
    candidates.dedup();
    let mut english = None;
    for path in candidates {
        if !path.exists() && crate::bilibili::source_identity(&path).is_none() {
            continue;
        }
        let cues = video_subtitles::load(lib, &path)?;
        if video_subtitles::has_chinese(&cues) {
            return Ok(path);
        }
        if !cues.is_empty() && english.is_none() {
            english = Some(path);
        }
    }
    english.context("没有已保存的英文字幕，请先为本P导入或生成英文字幕；未下载或重新识别")
}
