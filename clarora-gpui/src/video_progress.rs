//! Local-only per-video and per-part playback/reading progress.
//!
//! This intentionally stays out of the backup/sync allowlist: it identifies local
//! files and reading view state, while the legacy `last_video_position` remains
//! the portable fallback used by older backups.
use crate::{
    data::Library,
    video_library::{self, Collection},
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const KEY: &str = "video_progress_v1";
const VERSION: u8 = 1;

/// Whether two paths name the same media file.
///
/// The player may report the resolved path (`/private/var/...` on macOS) while
/// the library stores the symlinked one (`/var/...`). Comparing raw strings then
/// leaves a pending start waiting forever, so fall back to canonical paths.
pub fn same_media_path(left: &Path, right: &Path) -> bool {
    left == right
        || left
            .canonicalize()
            .ok()
            .zip(right.canonicalize().ok())
            .is_some_and(|(a, b)| a == b)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Resume {
    #[default]
    None,
    Continue,
    Replay,
}

pub fn resume(item: Option<&Item>) -> Resume {
    match item {
        Some(item) if item.completed => Resume::Replay,
        Some(item) if item.position > 0.5 => Resume::Continue,
        _ => Resume::None,
    }
}

/// Whether saving progress now must record the video as completed.
///
/// `completion_marked` is set when either the natural end or the final
/// sentence-repeat play finishes the video. Sentence repeat still owns the
/// player range after that mark, so `eof` alone would drop the completed flag on
/// the next save, for example when automatic next-part playback saves progress
/// right before switching away.
pub fn records_completed(
    completion_marked: bool,
    eof: bool,
    plain_playback: bool,
    sentence_repeat: Option<u32>,
) -> bool {
    completion_marked || (eof && plain_playback && sentence_repeat.is_none())
}

/// Sentence-repeat mode to bind when a video is opened.
///
/// A manual open uses the opened video's own saved mode, so picking an
/// unrelated video never inherits the previous file's choice. Automatic
/// next-video playback keeps the mode the user is practising right now:
/// the next video has no saved mode yet, and overwriting the active
/// "three plays per sentence" with `None` silently falls back to normal
/// playback.
pub fn sentence_repeat_on_open(
    saved: Option<u32>,
    current: Option<u32>,
    keep_current: bool,
) -> Option<u32> {
    if keep_current { current } else { saved }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Reading {
    #[serde(default)]
    pub tab: usize,
    #[serde(default)]
    pub transcript_open: bool,
    #[serde(default = "follow_default")]
    pub follow: bool,
    #[serde(default)]
    pub cue_start: Option<f64>,
    /// Playback cue anchor; may differ from `cue_start` when the user manually
    /// scrolled the subtitle list while following is off.
    #[serde(default)]
    pub active_start: Option<f64>,
    #[serde(default)]
    pub cue_offset: f32,
    /// Top visible transcript paragraph. Older snapshots only have a pixel
    /// offset and fall back to the playback cue.
    #[serde(default)]
    pub transcript_item: Option<usize>,
    /// Cue start of the manually read paragraph, used to re-anchor after the
    /// English transcript inserts or removes paragraphs.
    #[serde(default)]
    pub transcript_cue_start: Option<f64>,
    #[serde(default)]
    pub transcript_offset: f32,
    #[serde(default)]
    pub transcript_revision: String,
}

/// Manual scroll anchor of the part list for one series.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct PartsAnchor {
    #[serde(default)]
    pub index: usize,
    /// Fraction of the row above the viewport top, `0.0..1.0`.
    #[serde(default)]
    pub offset: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    #[serde(default)]
    pub position: f64,
    #[serde(default)]
    pub completed: bool,
    #[serde(default)]
    pub sentence_repeat: Option<u32>,
    #[serde(default)]
    pub repeat_mode: usize,
    #[serde(default)]
    pub reading: Reading,
    #[serde(default)]
    pub updated_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct State {
    version: u8,
    recent: Option<String>,
    items: BTreeMap<String, Item>,
    /// Manual part-list positions, keyed by source URL. Local-only like the
    /// rest of this file.
    #[serde(default)]
    parts: BTreeMap<String, PartsAnchor>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            version: VERSION,
            recent: None,
            items: BTreeMap::new(),
            parts: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Progress {
    state: State,
    /// A future/unknown stored format must not be overwritten by this build.
    write_locked: bool,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

fn normalized(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn part_number(video: &video_library::Video, path: &Path) -> Option<u32> {
    let path = normalized(path);
    let series = video.series.as_ref()?;
    series
        .parts
        .iter()
        .find(|part| {
            part.path
                .as_ref()
                .is_some_and(|part| normalized(part) == path)
        })
        .or_else(|| series.current.and_then(|index| series.parts.get(index)))
        .map(|part| part.number)
}

/// Stable playback identity: favorite ID plus part number, or a normalized local path.
pub fn item_key(collection: &Collection, path: &Path) -> String {
    let mut matches = collection.items.iter().filter(|video| video.contains(path));
    let selected = collection.selected.as_deref();
    let video = matches
        .clone()
        .find(|video| Some(video.id.as_str()) == selected)
        .or_else(|| matches.next());
    if let Some(video) = video {
        let part = part_number(video, path).unwrap_or(0);
        format!("v:{}:{part}", video.id)
    } else {
        format!("f:{}", normalized(path).to_string_lossy())
    }
}

pub fn series_item_key(
    collection: &Collection,
    series: &crate::bilibili::Series,
    index: usize,
) -> Option<String> {
    let video = collection
        .items
        .iter()
        .find(|video| {
            Some(video.id.as_str()) == collection.selected.as_deref()
                && video
                    .series
                    .as_ref()
                    .is_some_and(|old| old.base == series.base)
        })
        .or_else(|| {
            collection.items.iter().find(|video| {
                video
                    .series
                    .as_ref()
                    .is_some_and(|old| old.base == series.base)
            })
        })?;
    let part = series.parts.get(index)?.number;
    Some(format!("v:{}:{part}", video.id))
}

/// Stable identity of a series independent of the favorite that currently
/// owns it, so a manual part-list position survives collection changes.
pub fn series_key(series: &crate::bilibili::Series) -> String {
    format!("s:{}", series.base)
}

fn item_usable(item: &Item) -> bool {
    item.position.is_finite()
        && item.position >= 0.
        && item.reading.tab < 4
        && item.reading.cue_start.is_none_or(f64::is_finite)
        && item.reading.active_start.is_none_or(f64::is_finite)
        && item.reading.transcript_cue_start.is_none_or(f64::is_finite)
        && item.reading.cue_offset.is_finite()
        && item.reading.transcript_offset.is_finite()
}

/// Same validation as `Progress::load`, shared with restore merging so a bad
/// imported item can never replace a readable local one.
pub fn item_is_usable(item: &Item) -> bool {
    item_usable(item)
}

impl Progress {
    pub fn load(lib: &Library) -> Self {
        let saved = lib.setting(KEY).unwrap_or_default();
        if saved.is_empty() {
            return Self::default();
        }
        let Some(salvaged) = Self::merge_saved(&saved, "") else {
            return Self {
                state: State::default(),
                write_locked: true,
            };
        };
        let Ok(mut state) = serde_json::from_str::<State>(&salvaged) else {
            return Self {
                state: State::default(),
                write_locked: true,
            };
        };
        if state.version != VERSION {
            return Self {
                state: State::default(),
                write_locked: true,
            };
        }
        state
            .items
            .retain(|key, item| !key.is_empty() && item_usable(item));
        state.parts.retain(|key, anchor| {
            !key.is_empty() && anchor.offset.is_finite() && (0. ..1.).contains(&anchor.offset)
        });
        Self {
            state,
            write_locked: false,
        }
    }

    pub fn save(&self, lib: &Library) -> Result<()> {
        if self.write_locked {
            return Ok(());
        }
        lib.set_setting(KEY, &serde_json::to_string(&self.state)?)
    }

    /// Merge two persisted maps item-by-item, dropping only malformed entries
    /// instead of replacing a whole readable map or resurrecting a bad one.
    pub fn merge_saved(existing: &str, incoming: &str) -> Option<String> {
        fn collect(
            value: &Value,
        ) -> (
            BTreeMap<String, Item>,
            BTreeMap<String, PartsAnchor>,
            Option<String>,
        ) {
            let mut items = BTreeMap::new();
            let mut parts = BTreeMap::new();
            let mut recent = None;
            if let Some(object) = value.get("items").and_then(Value::as_object) {
                for (key, item) in object {
                    if key.is_empty() {
                        continue;
                    }
                    let Ok(mut parsed) = serde_json::from_value::<Item>(item.clone()) else {
                        continue;
                    };
                    // Discovery used to leak into saved reading state. Keep the
                    // bookmark and restore the transcript, not the resource panel.
                    if parsed.reading.tab == 4 {
                        parsed.reading.tab = 0;
                    }
                    if item_usable(&parsed) {
                        items.insert(key.clone(), parsed);
                    }
                }
            }
            if let Some(object) = value.get("parts").and_then(Value::as_object) {
                for (key, anchor) in object {
                    if key.is_empty() {
                        continue;
                    }
                    let Ok(parsed) = serde_json::from_value::<PartsAnchor>(anchor.clone()) else {
                        continue;
                    };
                    if parsed.offset.is_finite() && (0. ..1.).contains(&parsed.offset) {
                        parts.insert(key.clone(), parsed);
                    }
                }
            }
            if let Some(value) = value.get("recent").and_then(Value::as_str)
                && !value.is_empty()
            {
                recent = Some(value.to_owned());
            }
            (items, parts, recent)
        }
        let supported = |text: &str| -> Option<Value> {
            let value = serde_json::from_str::<Value>(text).ok()?;
            (value.get("version").and_then(Value::as_u64) == Some(u64::from(VERSION)))
                .then_some(value)
        };
        let existing = if existing.is_empty() {
            None
        } else {
            let Some(existing) = supported(existing) else {
                // An unsupported future format must never be rewritten as v1.
                return None;
            };
            Some(existing)
        };
        let incoming = if incoming.is_empty() {
            None
        } else {
            supported(incoming)
        };
        if existing.is_none() && incoming.is_none() {
            return None;
        }
        let (mut items, mut parts, mut recent) = existing.as_ref().map(collect).unwrap_or_default();
        if let Some(incoming) = &incoming {
            let (incoming_items, incoming_parts, incoming_recent) = collect(incoming);
            for (key, item) in incoming_items {
                let replace = items
                    .get(&key)
                    .is_none_or(|local| item.updated_ms > local.updated_ms);
                if replace {
                    items.insert(key, item);
                }
            }
            for (key, anchor) in incoming_parts {
                parts.entry(key).or_insert(anchor);
            }
            if recent.is_none() {
                recent = incoming_recent;
            }
        }
        serde_json::to_string(&State {
            version: VERSION,
            recent,
            items,
            parts,
        })
        .ok()
    }

    /// Check a persisted map before it is merged/written; one malformed item
    /// would otherwise make the whole setting unreadable on next load.
    pub fn is_valid_saved(value: &str) -> bool {
        let Ok(state) = serde_json::from_str::<State>(value) else {
            return false;
        };
        state.version == VERSION
            && state
                .items
                .iter()
                .all(|(key, item)| !key.is_empty() && item_usable(item))
            && state
                .parts
                .values()
                .all(|anchor| anchor.offset.is_finite() && (0. ..1.).contains(&anchor.offset))
    }

    /// Sort the home library without resolving file paths or querying the database per row.
    pub fn last_studied(&self, video: &video_library::Video) -> Option<u64> {
        let part = video
            .series
            .as_ref()
            .and_then(|s| s.current.and_then(|i| s.parts.get(i)))
            .map_or(0, |p| p.number);
        self.get(&format!("v:{}:{part}", video.id))
            .map(|item| item.updated_ms)
    }

    pub fn get(&self, key: &str) -> Option<&Item> {
        self.state.items.get(key)
    }

    /// Merge one favorite's progress into another while collapsing duplicate
    /// collection entries. Newer `updated_ms` wins on key collisions.
    pub fn remap_video_id(&mut self, old_id: &str, new_id: &str) -> bool {
        if old_id == new_id {
            return false;
        }
        let prefix = format!("v:{old_id}:");
        let replacement = format!("v:{new_id}:");
        let mut moved = Vec::new();
        for (key, item) in &self.state.items {
            if let Some(rest) = key.strip_prefix(&prefix) {
                moved.push((format!("{replacement}{rest}"), item.clone()));
            }
        }
        let mut changed = false;
        for (new_key, item) in moved {
            let replace = self
                .state
                .items
                .get(&new_key)
                .is_none_or(|existing| item.updated_ms >= existing.updated_ms);
            if replace {
                self.state.items.insert(new_key, item);
                changed = true;
            }
        }
        // Keep typed keys in step with legacy favorite IDs after a merge.
        let old_favorite = crate::video_model::favorite_uuid(old_id);
        let new_favorite = crate::video_model::favorite_uuid(new_id);
        for (old_prefix, new_prefix) in [
            (
                format!("vp:v2:{old_favorite}:"),
                format!("vp:v2:{new_favorite}:"),
            ),
            (
                format!("parts:v2:{old_favorite}"),
                format!("parts:v2:{new_favorite}"),
            ),
        ] {
            let mut moved = Vec::new();
            for (key, item) in &self.state.items {
                if let Some(rest) = key.strip_prefix(&old_prefix) {
                    moved.push((format!("{new_prefix}{rest}"), item.clone()));
                }
            }
            for (new_key, item) in moved {
                if self
                    .state
                    .items
                    .get(&new_key)
                    .is_none_or(|existing| item.updated_ms >= existing.updated_ms)
                {
                    self.state.items.insert(new_key, item);
                    changed = true;
                }
            }
            self.state
                .items
                .retain(|key, _| !key.starts_with(&old_prefix));
            if let Some(anchor) = self.state.parts.remove(old_prefix.trim_end_matches(':')) {
                self.state
                    .parts
                    .insert(new_prefix.trim_end_matches(':').to_owned(), anchor);
                changed = true;
            }
        }
        // Remove the old keys only after the merge so the iteration above stays valid.
        self.state.items.retain(|key, _| !key.starts_with(&prefix));
        if let Some(recent) = self
            .state
            .recent
            .as_ref()
            .filter(|key| key.starts_with(&prefix))
            .cloned()
        {
            self.state.recent = Some(recent.replacen(&prefix, &replacement, 1));
            changed = true;
        }
        changed
    }

    /// Move legacy path-keyed progress entries (`f:<path>`) to a new key.
    pub fn remap_path(&mut self, old: &Path, new: &Path) -> bool {
        let old = format!("f:{}", normalized(old).to_string_lossy());
        let new = format!("f:{}", normalized(new).to_string_lossy());
        if old == new {
            return false;
        }
        match self.state.items.remove(&old) {
            Some(item) => {
                let replace = self
                    .state
                    .items
                    .get(&new)
                    .is_none_or(|existing| item.updated_ms >= existing.updated_ms);
                if replace {
                    self.state.items.insert(new.clone(), item);
                }
                if self.state.recent.as_deref() == Some(old.as_str()) {
                    self.state.recent = Some(new);
                }
                true
            }
            None => false,
        }
    }

    /// Move one item to a new key when a favorite's local media path changes
    /// (for example after linking a fallback file). Returns true when moved.
    pub fn rekey(&mut self, old: &str, new: &str) -> bool {
        if old == new {
            return false;
        }
        let Some(item) = self.state.items.remove(old) else {
            return false;
        };
        self.state.items.insert(new.to_owned(), item);
        if self.state.recent.as_deref() == Some(old) {
            self.state.recent = Some(new.to_owned());
        }
        true
    }

    pub fn parts_anchor(&self, key: &str) -> Option<PartsAnchor> {
        self.state.parts.get(key).copied()
    }

    /// Read a typed progress item even when the instance suffix changed during
    /// restore/sync; favorite and part remain stable in the key.
    pub fn get_compatible(&self, key: &str) -> Option<Item> {
        if let Some(item) = self.state.items.get(key) {
            return Some(item.clone());
        }
        let base = key.rsplit_once(':')?.0;
        if !base.starts_with("vp:v2:") {
            return None;
        }
        let prefix = format!("{base}:");
        self.state
            .items
            .iter()
            .filter(|(candidate, _)| candidate.starts_with(&prefix))
            .max_by_key(|(_, item)| item.updated_ms)
            .map(|(_, item)| item.clone())
    }

    pub fn record_parts_anchor(&mut self, key: String, anchor: PartsAnchor) -> Result<()> {
        ensure!(
            !key.is_empty() && anchor.offset.is_finite() && (0. ..1.).contains(&anchor.offset),
            "选集阅读位置无效"
        );
        self.state.parts.insert(key, anchor);
        Ok(())
    }

    /// Record a typed `vp:v2` alias without changing the legacy recent key.
    pub fn record_alias(&mut self, key: String, mut item: Item) -> Result<()> {
        ensure!(
            !key.is_empty() && item.position.is_finite() && item.position >= 0.,
            "视频进度别名无效"
        );
        item.updated_ms = now_ms();
        self.state.items.insert(key, item);
        Ok(())
    }

    /// Record a typed `parts:v2` alias without disturbing the legacy anchor.
    pub fn record_parts_alias(&mut self, key: String, anchor: PartsAnchor) -> Result<()> {
        ensure!(
            !key.is_empty() && anchor.offset.is_finite() && (0. ..1.).contains(&anchor.offset),
            "选集锚点别名无效"
        );
        self.state.parts.insert(key, anchor);
        Ok(())
    }

    pub fn record(&mut self, key: String, mut item: Item) -> Result<()> {
        ensure!(
            !key.is_empty() && item.position.is_finite() && item.position >= 0.,
            "视频进度无效"
        );
        item.updated_ms = now_ms();
        self.state.recent = Some(key.clone());
        self.state.items.insert(key, item);
        Ok(())
    }

    /// Seed an item from the legacy single bookmark when the paths still match.
    pub fn seed_legacy(&mut self, lib: &Library, key: &str, path: &Path) {
        if self.state.items.contains_key(key) {
            return;
        }
        let Some(position) = legacy_position(lib, path) else {
            return;
        };
        let _ = self.record(
            key.to_owned(),
            Item {
                position,
                completed: false,
                sentence_repeat: None,
                repeat_mode: 0,
                reading: Reading::default(),
                updated_ms: 0,
            },
        );
    }
}

pub fn legacy_position(lib: &Library, path: &Path) -> Option<f64> {
    let value: serde_json::Value =
        serde_json::from_str(&lib.setting("last_video_position").ok()?).ok()?;
    (value["path"].as_str() == path.to_str())
        .then(|| value["position"].as_f64())
        .flatten()
        .filter(|position| position.is_finite() && *position >= 0.)
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            tab: 0,
            transcript_open: false,
            follow: true,
            cue_start: None,
            active_start: None,
            cue_offset: 0.,
            transcript_item: None,
            transcript_cue_start: None,
            transcript_offset: 0.,
            transcript_revision: String::new(),
        }
    }
}

fn follow_default() -> bool {
    true
}

impl Reading {
    pub fn for_cues(
        tab: usize,
        transcript_open: bool,
        cues: &[crate::subtitles::Cue],
        position: f64,
        transcript_offset: f32,
    ) -> Self {
        let cue_start = cues
            .iter()
            .find(|cue| position < cue.end)
            .map(|cue| cue.start);
        Self {
            tab,
            transcript_open,
            follow: true,
            cue_start,
            active_start: cue_start,
            cue_offset: 0.,
            transcript_item: None,
            transcript_cue_start: None,
            transcript_offset,
            transcript_revision: String::new(),
        }
    }
}

pub fn validate_item(item: &Item) -> Result<()> {
    ensure!(
        item.position.is_finite() && item.position >= 0.,
        "视频进度无效"
    );
    ensure!(item.reading.tab < 4, "视频阅读页签无效");
    Ok(())
}
