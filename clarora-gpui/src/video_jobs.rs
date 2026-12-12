//! A serial video subtitle queue independent of the foreground player and task slot.
use crate::{
    bilibili::Series,
    data::Library,
    language::TargetLang,
    process::{self, Cancel},
    subtitles::Cue,
    ui_language::UiLang,
    video_model, video_source, video_subtitles,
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
        // The downloader/obtainer has completed this part; record the source
        // identity here rather than inferring it from the cache path shape.
        if let Ok(origin) = crate::video_source::Origin::from_bilibili_series(series, index) {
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
    pub auto_generate_english: bool,
    pub source_cues: Option<Vec<Cue>>,
    pub model: Option<String>,
    pub targets: Vec<Option<video_model::TargetToken>>,
}
impl Plan {
    pub fn all(source_id: String, series: Series) -> Self {
        let paths: Vec<_> = series
            .parts
            .iter()
            .enumerate()
            .map(|(i, p)| (i, p.title.clone(), p.path.clone()))
            .collect();
        let paths_len = paths.len();
        Self {
            source_id,
            series: Some(series),
            paths,
            skip_existing: true,
            mode: Mode::English,
            auto_generate_english: false,
            source_cues: None,
            model: None,
            targets: vec![None; paths_len],
        }
    }
    pub fn translate_all(source_id: String, series: Series) -> Self {
        let mut plan = Self::all(source_id, series);
        plan.mode = Mode::Chinese;
        plan.auto_generate_english = true;
        plan
    }
    pub fn with_auto_generate_english(mut self, enabled: bool) -> Self {
        self.auto_generate_english = enabled;
        self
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
            auto_generate_english: false,
            source_cues: None,
            model: None,
            targets: vec![None; 1],
        }
    }
    pub fn translate_current(source_id: String, path: PathBuf, source: Vec<Cue>) -> Self {
        let mut plan = Self::current(source_id, path);
        plan.mode = Mode::Chinese;
        plan.skip_existing = false;
        plan.source_cues = Some(source);
        plan
    }
    pub fn with_targets(mut self, lib: &Library, favorite_id: &str) -> Result<Self> {
        let mut targets = Vec::with_capacity(self.paths.len());
        for (index, _, path) in &self.paths {
            let target = if let Some(series) = self.series.as_ref() {
                let part = video_model::PartKey::BilibiliPart(
                    series.parts.get(*index).map(|p| p.number).unwrap_or(1),
                );
                let slot_path = series
                    .parts
                    .get(*index)
                    .and_then(|part| part.path.clone())
                    .or_else(|| {
                        series
                            .url(*index)
                            .ok()
                            .and_then(|url| crate::bilibili::source_path(lib, &url).ok())
                    })
                    .context("TASK_TARGET_NOT_READY · 无法确定分P下载槽位")?;
                Some(
                    video_model::ensure_target_slot(lib, favorite_id, &part, &slot_path)
                        .map_err(anyhow::Error::msg)?,
                )
            } else {
                match path.as_deref() {
                    Some(path) => video_model::target_for_path(lib, favorite_id, path)?,
                    None => None,
                }
            };
            targets.push(target);
        }
        self.targets = targets;
        Ok(self)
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
        target: Option<video_model::TargetToken>,
    },
    Ready {
        source_id: String,
        path: PathBuf,
        subtitle: String,
        cues: Vec<Cue>,
        target: Option<video_model::TargetToken>,
    },
    Finished(Report),
}
pub struct Job {
    pub mode: Mode,
    pub translation_target: TargetLang,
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
        let translation = video_subtitles::TranslationSettings::from_library(&lib);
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
                if let Some(expected) = plan.targets.get(done).and_then(Option::as_ref) {
                    let current =
                        video_model::target_token(&lib, &expected.favorite_id, &expected.part);
                    if !matches!(current, Ok(Some(ref actual)) if actual == expected) {
                        let _ = tx.send(Event::Progress(format!(
                            "已处理 {done}/{} · {title}\nTASK_STALE · 目标收藏/分P/实例已变化，跳过",
                            report.total
                        )));
                        report.failed.push((title.clone(), "TASK_STALE".into()));
                        continue;
                    }
                }
                let target = plan.targets.get(done).and_then(Clone::clone);
                let label = if plan.series.is_some() {
                    format!("P{} · {title}", index + 1)
                } else {
                    title.clone()
                };
                let progress = |stage: &str| {
                    let total = report.total;
                    let detail = if mode == Mode::Chinese && translation.ui == UiLang::Es {
                        format!("Procesadas {done}/{total} · {label}\n{stage}")
                    } else {
                        format!("已处理 {done}/{total} · {label}\n{stage}")
                    };
                    let _ = tx.send(Event::Progress(detail));
                };
                let checking = if mode == Mode::Chinese {
                    let name = translation.ui.translation_name(translation.target);
                    match translation.ui {
                        UiLang::Zh => {
                            if plan.auto_generate_english {
                                format!(
                                    "正在检查已有字幕；已有{name}会跳过，缺少英文会自动先生成英文再翻译"
                                )
                            } else {
                                format!("正在检查已有字幕；已有{name}会跳过，不下载视频或重新识别")
                            }
                        }
                        UiLang::Es => {
                            if plan.auto_generate_english {
                                format!(
                                    "Comprobando los subtítulos guardados. Se omitirán las partes con {name}; si faltan subtítulos en inglés, se generarán primero."
                                )
                            } else {
                                format!(
                                    "Comprobando los subtítulos guardados. Se omitirán las partes que ya tengan subtítulos en {name}."
                                )
                            }
                        }
                    }
                } else {
                    "正在准备视频，未下载的分P会先下载".to_string()
                };
                progress(&checking);
                let mut generated_english = false;
                let result = (|| -> Result<bool> {
                    if mode == Mode::Chinese {
                        if !plan.skip_existing
                            && let Some(source) = plan.source_cues.as_ref()
                            && let Some(path) = input.clone()
                        {
                            let (subtitle, cues) = match target.as_ref() {
                                Some(expected) => {
                                    video_subtitles::translate_with_progress_for_target(
                                        &lib, &path, source, &token, expected, progress,
                                    )?
                                }
                                None => video_subtitles::translate_with_progress(
                                    &lib, &path, source, &token, progress,
                                )?,
                            };
                            if let Some(expected) = plan.targets.get(done).and_then(Option::as_ref)
                                && !video_model::target_is_current(&lib, expected)
                            {
                                anyhow::bail!("TASK_STALE · 翻译目标已变化，结果未写回");
                            }
                            let _ = tx.send(Event::Ready {
                                source_id: plan.source_id.clone(),
                                path,
                                subtitle,
                                cues,
                                target: target.clone(),
                            });
                            return Ok(true);
                        }
                        let path = match find_saved_translation_path(
                            &lib,
                            plan.series.as_ref(),
                            *index,
                            input.as_deref(),
                            &downloads,
                            target.as_ref().map(|token| token.instance_id.as_str()),
                            translation.target,
                        )? {
                            Some(path) => path,
                            None if !plan.auto_generate_english => {
                                anyhow::bail!(
                                    "没有已保存的英文字幕，请先为本P导入或生成英文字幕；未下载或重新识别"
                                );
                            }
                            None => {
                                progress(match translation.ui {
                                    UiLang::Zh => "未找到英文字幕，正在自动准备视频并生成英文字幕…",
                                    UiLang::Es => {
                                        "Sin subtítulos en inglés; descargando y generando subtítulos en inglés…"
                                    }
                                });
                                let path = obtain_part_media(
                                    &lib,
                                    &plan,
                                    done,
                                    *index,
                                    input.as_deref(),
                                    &downloads,
                                    &token,
                                    &tx,
                                )?;
                                ensure!(!token.load(Ordering::SeqCst), "已取消");
                                if let Some(expected) =
                                    plan.targets.get(done).and_then(Option::as_ref)
                                    && !video_model::target_is_current(&lib, expected)
                                {
                                    anyhow::bail!("TASK_STALE · 转写目标已变化，未开始生成");
                                }
                                let cues = video_subtitles::transcribe_with_progress_model(
                                    &lib,
                                    &path,
                                    &token,
                                    plan.model.as_deref(),
                                    progress,
                                )?;
                                if let Some(expected) =
                                    plan.targets.get(done).and_then(Option::as_ref)
                                    && !video_model::target_is_current(&lib, expected)
                                {
                                    anyhow::bail!("TASK_STALE · 任务目标已变化，结果未写回");
                                }
                                progress(match translation.ui {
                                    UiLang::Zh => "已生成英文字幕，正在保存并翻译…",
                                    UiLang::Es => {
                                        "Subtítulos en inglés listos; guardando y traduciendo…"
                                    }
                                });
                                let subtitle = match plan.targets.get(done).and_then(Option::as_ref)
                                {
                                    Some(expected) => video_subtitles::save_for_instance(
                                        &lib,
                                        &path,
                                        &cues,
                                        &token,
                                        &expected.instance_id,
                                        expected,
                                    )?,
                                    None => video_subtitles::save(&lib, &path, &cues, &token)?,
                                };
                                generated_english = true;
                                let _ = tx.send(Event::Ready {
                                    source_id: plan.source_id.clone(),
                                    path: path.clone(),
                                    subtitle,
                                    cues,
                                    target: target.clone(),
                                });
                                path
                            }
                        };
                        let translated = video_subtitles::translate_cached_with_checkpoint(
                            &lib,
                            &path,
                            translation,
                            target.as_ref(),
                            &token,
                            progress,
                            || {
                                ensure!(
                                    target.as_ref().is_none_or(|expected| {
                                        video_model::target_is_current(&lib, expected)
                                    }),
                                    "TASK_STALE · 翻译目标已变化，结果未写回"
                                );
                                Ok(())
                            },
                        )?;
                        if let Some((subtitle, cues)) = translated {
                            if let Some(expected) = plan.targets.get(done).and_then(Option::as_ref)
                                && !video_model::target_is_current(&lib, expected)
                            {
                                anyhow::bail!("TASK_STALE · 翻译目标已变化，结果未写回");
                            }
                            let _ = tx.send(Event::Ready {
                                source_id: plan.source_id.clone(),
                                path,
                                subtitle,
                                cues,
                                target: target.clone(),
                            });
                            return Ok(true);
                        }
                        return Ok(false);
                    }
                    let path = obtain_part_media(
                        &lib,
                        &plan,
                        done,
                        *index,
                        input.as_deref(),
                        &downloads,
                        &token,
                        &tx,
                    )?;
                    ensure!(!token.load(Ordering::SeqCst), "已取消");
                    if plan.skip_existing {
                        let existing = match plan.targets.get(done).and_then(Option::as_ref) {
                            Some(expected) => video_subtitles::load_for_instance(
                                &lib,
                                &path,
                                &expected.instance_id,
                            )?,
                            None => video_subtitles::load(&lib, &path)?,
                        };
                        if !existing.is_empty() {
                            progress("已有字幕，跳过");
                            return Ok(false);
                        }
                    }
                    if let Some(expected) = plan.targets.get(done).and_then(Option::as_ref)
                        && !video_model::target_is_current(&lib, expected)
                    {
                        anyhow::bail!("TASK_STALE · 转写目标已变化，未开始生成");
                    }
                    let cues = video_subtitles::transcribe_with_progress_model(
                        &lib,
                        &path,
                        &token,
                        plan.model.as_deref(),
                        progress,
                    )?;
                    // Re-check after the long transcription and before any cache
                    // write, so a stale target cannot leave a written subtitle.
                    if let Some(expected) = plan.targets.get(done).and_then(Option::as_ref)
                        && !video_model::target_is_current(&lib, expected)
                    {
                        anyhow::bail!("TASK_STALE · 任务目标已变化，结果未写回");
                    }
                    progress("3/3 · 正在保存字幕");
                    let subtitle = match plan.targets.get(done).and_then(Option::as_ref) {
                        Some(expected) => video_subtitles::save_for_instance(
                            &lib,
                            &path,
                            &cues,
                            &token,
                            &expected.instance_id,
                            expected,
                        )?,
                        None => video_subtitles::save(&lib, &path, &cues, &token)?,
                    };
                    let _ = tx.send(Event::Ready {
                        source_id: plan.source_id.clone(),
                        path,
                        subtitle,
                        cues,
                        target: target.clone(),
                    });
                    Ok(true)
                })();
                if generated_english {
                    report.generated += 1;
                }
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
            translation_target: translation.target,
            source_id,
            cancel,
            events,
            done,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn obtain_part_media(
    lib: &Library,
    plan: &Plan,
    done: usize,
    index: usize,
    input: Option<&Path>,
    downloads: &Downloads,
    token: &Cancel,
    tx: &mpsc::Sender<Event>,
) -> Result<PathBuf> {
    if let Some(series) = &plan.series {
        let mut p = downloads.obtain(lib, series, index, token)?;
        if let Some(expected) = plan.targets.get(done).and_then(Option::as_ref) {
            // Install into a stable slot with one atomic rename before
            // the typed graph records it as available.
            if let Some(slot) = series
                .parts
                .get(index)
                .and_then(|part| part.path.clone())
                .or_else(|| {
                    series
                        .url(index)
                        .ok()
                        .and_then(|url| crate::bilibili::source_path(lib, &url).ok())
                })
                && slot != p
            {
                if let Some(parent) = slot.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                anyhow::ensure!(
                    video_model::install_download_at(lib, expected, &p, Some(&slot))?,
                    "TASK_STALE · 下载目标已变化或路径冲突，未写回"
                );
                p = slot;
            } else {
                anyhow::ensure!(
                    video_model::install_download(lib, expected, &p)?,
                    "TASK_STALE · 下载目标已变化或路径冲突，未写回"
                );
            }
        }
        let _ = tx.send(Event::Downloaded {
            source_id: plan.source_id.clone(),
            index,
            path: p.clone(),
            target: plan.targets.get(done).and_then(Clone::clone),
        });
        Ok(p)
    } else {
        input.map(Path::to_path_buf).context("视频路径不存在")
    }
}

/// Translation needs subtitle identity, not playable media. Restored Bilibili
/// cache slots remain addressable while the actual video file is absent.
fn find_saved_translation_path(
    lib: &Library,
    series: Option<&Series>,
    index: usize,
    input: Option<&Path>,
    downloads: &Downloads,
    instance: Option<&str>,
    translation_target: TargetLang,
) -> Result<Option<PathBuf>> {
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
        let cues = match instance {
            Some(instance) => video_subtitles::load_for_instance(lib, &path, instance)?,
            None => video_subtitles::load(lib, &path)?,
        };
        if crate::subtitles::has_translation(&cues, translation_target) {
            return Ok(Some(path));
        }
        if !cues.is_empty() && english.is_none() {
            english = Some(path);
        }
    }
    Ok(english)
}
