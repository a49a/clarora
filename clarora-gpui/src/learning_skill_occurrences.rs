//! Bounded, cancellable, read-only scans of local materials for Skill
//! patterns. No network requests and no writes; rendering only reads results
//! published by the background controller.
use crate::{
    annotations, audio_tools,
    data::{Library, text},
    learning_skill_heuristic::{HeuristicRuntime, SkillHeuristicSpec},
    learning_skills::PatternMatcher,
    process::Cancel,
    sentence_search::{Hit, Scope},
    subtitles::{self, Cue},
    video_library, video_subtitles,
};
use anyhow::{Result, ensure};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

/// Maximum number of occurrence rows retained for preview. `total_hits`
/// continues counting past this cap and `truncated` reports the overflow.
pub const MAX_HITS: usize = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum OccurrenceKind {
    Audio,
    Video,
    Card,
    Annotation,
}

impl OccurrenceKind {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Audio => "audio",
            Self::Video => "video",
            Self::Card => "card",
            Self::Annotation => "annotation",
        }
    }

    pub fn from_tag(tag: &str) -> Option<Self> {
        match tag.trim() {
            "audio" => Some(Self::Audio),
            "video" => Some(Self::Video),
            "card" => Some(Self::Card),
            "annotation" => Some(Self::Annotation),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum OccurrenceTarget {
    Audio {
        audio_id: String,
        practice_id: String,
        path: PathBuf,
        start: f64,
        end: f64,
    },
    Video {
        path: PathBuf,
        start: f64,
        end: f64,
    },
    Card {
        kind: String,
        id: String,
    },
    Annotation {
        id: String,
    },
}

#[derive(Clone, Debug)]
pub struct SkillOccurrence {
    pub kind: OccurrenceKind,
    pub material_label: String,
    pub location_label: String,
    pub text: String,
    pub reason: String,
    pub matched_ranges: Vec<Range<usize>>,
    pub target: OccurrenceTarget,
    pub audition: Option<Hit>,
    /// Cached availability so renders decide whether to show audition without
    /// touching the filesystem.
    pub media_available: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ScanResult {
    pub occurrences: Vec<SkillOccurrence>,
    pub total_hits: usize,
    pub truncated: bool,
}

fn check(cancel: &Cancel) -> Result<()> {
    ensure!(!cancel.load(Ordering::SeqCst), "已取消扫描");
    Ok(())
}

fn format_time(seconds: f64) -> String {
    let total = seconds.max(0.).floor() as u64;
    format!("{:02}:{:02}", total / 60, total % 60)
}

fn valid_range(start: f64, end: f64) -> bool {
    start.is_finite() && end.is_finite() && start >= 0. && end > start
}

fn registered(path: &Path, kind: u8, seen: &mut BTreeSet<(u8, PathBuf)>) -> bool {
    seen.insert((
        kind,
        path.canonicalize().unwrap_or_else(|_| path.to_path_buf()),
    ))
}

#[allow(clippy::too_many_arguments)]
fn record(
    out: &mut dyn FnMut(SkillOccurrence),
    kind: OccurrenceKind,
    material_label: String,
    location_label: String,
    text: String,
    matched_ranges: Vec<Range<usize>>,
    target: OccurrenceTarget,
    audition: Option<Hit>,
    media_available: bool,
) {
    if matched_ranges.is_empty() {
        return;
    }
    out(SkillOccurrence {
        reason: String::new(),
        kind,
        material_label,
        location_label,
        text,
        matched_ranges,
        target,
        audition,
        media_available,
    });
}

pub fn scan(lib: &Library, patterns: &[String], cancel: &Cancel) -> Result<ScanResult> {
    check(cancel)?;
    let matcher = PatternMatcher::from_patterns(patterns);
    let mut out = ScanResult::default();
    if matcher.is_empty() {
        return Ok(out);
    }
    visit(
        lib,
        &|text| matcher.find_ranges(text),
        cancel,
        false,
        &mut |occurrence| {
            out.total_hits += 1;
            if out.occurrences.len() < MAX_HITS {
                out.occurrences.push(occurrence);
            }
        },
    )?;
    check(cancel)?;
    out.truncated = out.total_hits > out.occurrences.len();
    Ok(out)
}

pub fn scan_heuristic(
    lib: &Library,
    spec: &SkillHeuristicSpec,
    runtime: &HeuristicRuntime,
    cancel: &Cancel,
) -> Result<ScanResult> {
    check(cancel)?;
    let mut out = ScanResult::default();
    visit(
        lib,
        &|text| {
            if cancel.load(Ordering::SeqCst) {
                return Vec::new();
            }
            runtime
                .eval_text_sync(spec, text)
                .unwrap_or_else(|_| Vec::new())
        },
        cancel,
        false,
        &mut |occurrence| {
            out.total_hits += 1;
            if out.occurrences.len() < MAX_HITS {
                out.occurrences.push(occurrence);
            }
        },
    )?;
    check(cancel)?;
    out.truncated = out.total_hits > out.occurrences.len();
    Ok(out)
}

pub(crate) fn visit(
    lib: &Library,
    matcher: &dyn Fn(&str) -> Vec<Range<usize>>,
    cancel: &Cancel,
    prefer_annotation_cue: bool,
    out: &mut dyn FnMut(SkillOccurrence),
) -> Result<()> {
    scan_audio(lib, matcher, cancel, out)?;
    scan_video(lib, matcher, cancel, out)?;
    scan_cards(lib, matcher, cancel, out)?;
    scan_annotations(lib, matcher, cancel, prefer_annotation_cue, out)?;
    check(cancel)
}

fn scan_audio(
    lib: &Library,
    matcher: &dyn Fn(&str) -> Vec<Range<usize>>,
    cancel: &Cancel,
    out: &mut dyn FnMut(SkillOccurrence),
) -> Result<()> {
    let groups: BTreeMap<_, _> = lib
        .list("listening_practices")?
        .iter()
        .map(|row| (text(row, "id"), text(row, "name")))
        .collect();
    let audios = lib.list("listening_audios")?;
    let merges = audio_tools::Catalog::load(lib, &audios)?;
    let mut seen = BTreeSet::new();
    struct Source {
        id: String,
        practice_id: String,
        label: String,
        group: String,
        path: PathBuf,
        subtitle: PathBuf,
    }
    let mut sources = Vec::new();
    for row in &audios {
        check(cancel)?;
        let id = text(row, "id");
        if merges.hidden(&id) {
            continue;
        }
        let path = PathBuf::from(text(row, "audio_uri"));
        if !registered(&path, 0, &mut seen) {
            continue;
        }
        let practice_id = text(row, "practice_id");
        let name = text(row, "name").trim().to_string();
        let group = groups
            .get(&practice_id)
            .cloned()
            .unwrap_or_default()
            .trim()
            .to_string();
        let label = if !name.is_empty() {
            name
        } else if !group.is_empty() {
            group.clone()
        } else {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "音频".into())
        };
        sources.push(Source {
            id,
            practice_id,
            label,
            group,
            path,
            subtitle: PathBuf::from(text(row, "subtitle_uri")),
        });
    }
    sources.sort_by(|a, b| {
        (&a.group, &a.label, &a.path, &a.id).cmp(&(&b.group, &b.label, &b.path, &b.id))
    });
    for source in sources {
        check(cancel)?;
        if source.subtitle.as_os_str().is_empty() || !source.subtitle.is_file() {
            continue;
        }
        let Ok(metadata) = fs::metadata(&source.subtitle) else {
            continue;
        };
        if metadata.len() > 16 * 1024 * 1024 {
            continue;
        }
        let Ok(body) = fs::read_to_string(&source.subtitle) else {
            continue;
        };
        if !body.contains("-->") {
            continue;
        }
        let cues = subtitles::parse(&body);
        let media_available = source.path.is_file();
        for cue in cues {
            check(cancel)?;
            if cue.text.len() > 16 * 1024 || !valid_range(cue.start, cue.end) {
                continue;
            }
            let (original, translation) = subtitles::languages(std::slice::from_ref(&cue));
            if original.trim().is_empty() {
                continue;
            }
            let ranges = matcher(&original);
            if ranges.is_empty() {
                continue;
            }
            let hit = Hit {
                kind: Scope::Audio,
                label: source.label.clone(),
                group: source.group.clone(),
                path: source.path.clone(),
                cue: cue.clone(),
                english: original.clone(),
                translation,
            };
            record(
                out,
                OccurrenceKind::Audio,
                source.label.clone(),
                format_time(cue.start),
                original,
                ranges,
                OccurrenceTarget::Audio {
                    audio_id: source.id.clone(),
                    practice_id: source.practice_id.clone(),
                    path: source.path.clone(),
                    start: cue.start,
                    end: cue.end,
                },
                Some(hit),
                media_available,
            );
        }
    }
    Ok(())
}

fn scan_video(
    lib: &Library,
    matcher: &dyn Fn(&str) -> Vec<Range<usize>>,
    cancel: &Cancel,
    out: &mut dyn FnMut(SkillOccurrence),
) -> Result<()> {
    let Ok(collection) = video_library::Collection::load_read_only(lib) else {
        return Ok(());
    };
    let mut seen = BTreeSet::new();
    struct Source {
        path: PathBuf,
        group: String,
        label: String,
        part: u32,
    }
    let mut sources = Vec::new();
    for video in &collection.items {
        check(cancel)?;
        if let Some(series) = &video.series {
            for part in &series.parts {
                check(cancel)?;
                let Some(path) = part.path.clone() else {
                    continue;
                };
                if !registered(&path, 1, &mut seen) {
                    continue;
                }
                let part_title = part.title.trim();
                let label = if part_title.is_empty() {
                    format!("P{}", part.number)
                } else {
                    format!("P{} · {}", part.number, part_title)
                };
                sources.push(Source {
                    path,
                    group: video.title.trim().to_string(),
                    label,
                    part: part.number,
                });
            }
        } else if !video.path.as_os_str().is_empty() && registered(&video.path, 1, &mut seen) {
            let title = video.title.trim();
            let label = if !title.is_empty() {
                title.to_string()
            } else {
                video
                    .path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "视频".into())
            };
            sources.push(Source {
                path: video.path.clone(),
                group: String::new(),
                label,
                part: 0,
            });
        }
    }
    sources.sort_by(|a, b| {
        (&a.group, a.part, &a.label, &a.path).cmp(&(&b.group, b.part, &b.label, &b.path))
    });
    let batch_reader = video_subtitles::BatchReader::open(lib).ok();
    for source in sources {
        check(cancel)?;
        let loaded = match &batch_reader {
            Some(reader) => reader.load(lib, &source.path),
            None => video_subtitles::load(lib, &source.path),
        };
        let Ok(cues) = loaded else {
            continue;
        };
        let material_label = if source.group.is_empty() {
            source.label.clone()
        } else if source.label.is_empty() {
            source.group.clone()
        } else {
            format!("{} · {}", source.group, source.label)
        };
        let media_available = source.path.is_file();
        for cue in cues {
            check(cancel)?;
            if cue.text.len() > 16 * 1024 || !valid_range(cue.start, cue.end) {
                continue;
            }
            let (original, translation) = subtitles::languages(std::slice::from_ref(&cue));
            if original.trim().is_empty() {
                continue;
            }
            let ranges = matcher(&original);
            if ranges.is_empty() {
                continue;
            }
            let hit = Hit {
                kind: Scope::Video,
                label: material_label.clone(),
                group: source.group.clone(),
                path: source.path.clone(),
                cue: cue.clone(),
                english: original.clone(),
                translation,
            };
            record(
                out,
                OccurrenceKind::Video,
                material_label.clone(),
                format_time(cue.start),
                original,
                ranges,
                OccurrenceTarget::Video {
                    path: source.path.clone(),
                    start: cue.start,
                    end: cue.end,
                },
                Some(hit),
                media_available,
            );
        }
    }
    Ok(())
}

fn scan_cards(
    lib: &Library,
    matcher: &dyn Fn(&str) -> Vec<Range<usize>>,
    cancel: &Cancel,
    out: &mut dyn FnMut(SkillOccurrence),
) -> Result<()> {
    let audio_names: BTreeMap<String, String> = lib
        .rows("SELECT audio_uri,name FROM listening_audios", &[])?
        .into_iter()
        .filter_map(|row| {
            let uri = text(&row, "audio_uri");
            let name = text(&row, "name").trim().to_string();
            (!uri.is_empty() && !name.is_empty()).then_some((uri, name))
        })
        .collect();
    for row in lib.rows(
        "SELECT id,en_text,zh_text,audio_uri,start_ms,end_ms FROM clip_cards ORDER BY created_at,id",
        &[],
    )? {
        check(cancel)?;
        let id = text(&row, "id");
        let text_value = text(&row, "en_text");
        let ranges = matcher(&text_value);
        if ranges.is_empty() {
            continue;
        }
        let audio_uri = text(&row, "audio_uri");
        let audio_path = PathBuf::from(&audio_uri);
        let start_ms = row.get("start_ms").and_then(Value::as_f64).unwrap_or(0.);
        let end_ms = row.get("end_ms").and_then(Value::as_f64).unwrap_or(0.);
        let start = start_ms / 1000.;
        let end = end_ms / 1000.;
        let has_timing = !audio_uri.is_empty() && valid_range(start, end);
        let material_label = audio_names
            .get(&audio_uri)
            .cloned()
            .or_else(|| {
                audio_path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .filter(|name| !name.is_empty())
            })
            .unwrap_or_else(|| "音频片段卡".into());
        let location_label = if has_timing {
            format_time(start)
        } else {
            String::new()
        };
        let audition = has_timing.then(|| Hit {
            kind: Scope::Audio,
            label: material_label.clone(),
            group: String::new(),
            path: audio_path.clone(),
            cue: Cue {
                start,
                end,
                text: text_value.clone(),
                track: None,
            },
            english: text_value.clone(),
            translation: text(&row, "zh_text"),
        });
        let media_available = has_timing && audio_path.is_file();
        record(
            out,
            OccurrenceKind::Card,
            material_label,
            location_label,
            text_value,
            ranges,
            OccurrenceTarget::Card { kind: "clip".into(), id },
            audition,
            media_available,
        );
    }
    for row in lib.rows(
        "SELECT id,text FROM sentence_cards ORDER BY created_at,id",
        &[],
    )? {
        check(cancel)?;
        let id = text(&row, "id");
        let text_value = text(&row, "text");
        let ranges = matcher(&text_value);
        if ranges.is_empty() {
            continue;
        }
        record(
            out,
            OccurrenceKind::Card,
            "句子卡".into(),
            String::new(),
            text_value,
            ranges,
            OccurrenceTarget::Card {
                kind: "sentence".into(),
                id,
            },
            None,
            false,
        );
    }
    for row in lib.rows(
        "SELECT id,question FROM ai_cards ORDER BY created_at,id",
        &[],
    )? {
        check(cancel)?;
        let id = text(&row, "id");
        let text_value = text(&row, "question");
        let ranges = matcher(&text_value);
        if ranges.is_empty() {
            continue;
        }
        record(
            out,
            OccurrenceKind::Card,
            "AI 问答卡".into(),
            String::new(),
            text_value,
            ranges,
            OccurrenceTarget::Card {
                kind: "ai".into(),
                id,
            },
            None,
            false,
        );
    }
    Ok(())
}

fn scan_annotations(
    lib: &Library,
    matcher: &dyn Fn(&str) -> Vec<Range<usize>>,
    cancel: &Cancel,
    prefer_cue: bool,
    out: &mut dyn FnMut(SkillOccurrence),
) -> Result<()> {
    let audio_names: BTreeMap<String, String> = lib
        .rows("SELECT id,name FROM listening_audios", &[])?
        .into_iter()
        .map(|row| (text(&row, "id"), text(&row, "name")))
        .collect();
    let rows = lib.rows(
        "SELECT payload FROM ai_records WHERE kind=?1 ORDER BY created_at DESC, id DESC",
        &[annotations::KIND.to_string().into()],
    )?;
    for row in &rows {
        check(cancel)?;
        let Ok(annotation) = serde_json::from_str::<annotations::Annotation>(&text(row, "payload"))
        else {
            continue;
        };
        let texts = if prefer_cue {
            [&annotation.cue_text, &annotation.quote]
        } else {
            [&annotation.quote, &annotation.cue_text]
        };
        let Some((text_value, ranges)) = texts.into_iter().find_map(|text| {
            let ranges = matcher(text);
            (!ranges.is_empty()).then(|| (text.clone(), ranges))
        }) else {
            continue;
        };
        let material_label = match annotation.target_kind.as_str() {
            annotations::AUDIO => audio_names
                .get(&annotation.target_id)
                .map(|name| name.trim())
                .filter(|name| !name.is_empty())
                .unwrap_or("音频批注")
                .to_string(),
            annotations::VIDEO => "视频批注".into(),
            annotations::CARD => "闪卡批注".into(),
            _ => "批注".into(),
        };
        let location_label = if valid_range(annotation.start, annotation.end) {
            format_time(annotation.start)
        } else {
            String::new()
        };
        record(
            out,
            OccurrenceKind::Annotation,
            material_label,
            location_label,
            text_value,
            ranges,
            OccurrenceTarget::Annotation { id: annotation.id },
            None,
            false,
        );
    }
    Ok(())
}

// --- Background controller -------------------------------------------------

type Response = std::result::Result<ScanResult, String>;

enum ScanQuery {
    Patterns(Vec<String>),
    Heuristic(SkillHeuristicSpec),
}

struct Job {
    generation: u64,
    lib: Library,
    key: String,
    query: ScanQuery,
    runtime: Option<HeuristicRuntime>,
    cancel: Cancel,
}

#[derive(Default)]
struct Mailbox {
    generation: u64,
    pending: Option<Job>,
    completed: Option<(u64, String, Response)>,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    mailbox: Mutex<Mailbox>,
    ready: Condvar,
}

#[derive(Clone, Debug)]
pub struct ScanResponse {
    pub key: String,
    pub result: std::result::Result<ScanResult, String>,
}

/// One worker per UI area, with only the latest patterns retained. Requests
/// automatically cancel the previous scan and stale results are never published.
#[derive(Default)]
pub struct Controller {
    shared: Arc<Shared>,
    generation: u64,
    wanted: Option<u64>,
    cancel: Option<Cancel>,
    started: bool,
}

impl Controller {
    pub fn request(&mut self, lib: &Library, key: String, patterns: Vec<String>) {
        self.enqueue(lib, key, ScanQuery::Patterns(patterns), None);
    }

    pub fn request_heuristic(
        &mut self,
        lib: &Library,
        key: String,
        spec: SkillHeuristicSpec,
        runtime: HeuristicRuntime,
    ) {
        self.enqueue(lib, key, ScanQuery::Heuristic(spec), Some(runtime));
    }

    fn enqueue(
        &mut self,
        lib: &Library,
        key: String,
        query: ScanQuery,
        runtime: Option<HeuristicRuntime>,
    ) {
        self.cancel();
        let generation = self.generation;
        self.wanted = Some(generation);
        let cancel: Cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        {
            let mut mailbox = self
                .shared
                .mailbox
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            mailbox.pending = Some(Job {
                generation,
                lib: lib.clone(),
                key,
                query,
                runtime,
                cancel,
            });
        }
        if !self.started {
            let shared = self.shared.clone();
            match std::thread::Builder::new()
                .name("clarora-skill-occurrences".into())
                .spawn(move || worker(shared))
            {
                Ok(_) => self.started = true,
                Err(error) => {
                    let mut mailbox = self
                        .shared
                        .mailbox
                        .lock()
                        .unwrap_or_else(|error| error.into_inner());
                    if let Some(job) = mailbox.pending.take() {
                        mailbox.completed = Some((
                            job.generation,
                            job.key,
                            Err(format!("无法启动扫描：{error}")),
                        ));
                    }
                }
            }
        }
        self.shared.ready.notify_one();
    }

    pub fn is_loading(&self) -> bool {
        self.wanted.is_some()
    }

    pub fn poll(&mut self) -> Option<ScanResponse> {
        let (generation, key, result) = self
            .shared
            .mailbox
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .completed
            .take()?;
        if self.wanted != Some(generation) {
            return None;
        }
        self.wanted = None;
        self.cancel = None;
        Some(ScanResponse { key, result })
    }

    pub fn cancel(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::SeqCst);
        }
        self.generation = self.generation.wrapping_add(1);
        self.wanted = None;
        let mut mailbox = self
            .shared
            .mailbox
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        mailbox.generation = self.generation;
        mailbox.pending = None;
        mailbox.completed = None;
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        self.cancel();
        self.shared
            .mailbox
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .closed = true;
        self.shared.ready.notify_one();
    }
}

fn worker(shared: Arc<Shared>) {
    loop {
        let job = {
            let mut mailbox = shared
                .mailbox
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            while mailbox.pending.is_none() && !mailbox.closed {
                mailbox = shared
                    .ready
                    .wait(mailbox)
                    .unwrap_or_else(|error| error.into_inner());
            }
            if mailbox.closed {
                return;
            }
            mailbox.pending.take().unwrap()
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match &job.query {
            ScanQuery::Patterns(patterns) => scan(&job.lib, patterns, &job.cancel),
            ScanQuery::Heuristic(spec) => {
                let Some(runtime) = &job.runtime else {
                    anyhow::bail!("本地规则运行器不可用");
                };
                scan_heuristic(&job.lib, spec, runtime, &job.cancel)
            }
        }))
        .map_err(|_| "扫描线程异常，请重试".to_string())
        .and_then(|result| result.map_err(|error| format!("{error:#}")));
        let mut mailbox = shared
            .mailbox
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if mailbox.closed {
            return;
        }
        if mailbox.generation == job.generation && !job.cancel.load(Ordering::SeqCst) {
            mailbox.completed = Some((job.generation, job.key, result));
        }
    }
}
