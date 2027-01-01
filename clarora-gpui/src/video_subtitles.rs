//! Video-bound ASR subtitles, independent of listening-library selection.
use crate::{
    ai,
    data::{Library, id},
    language::TargetLang,
    process::{self, Cancel},
    subtitles::{self, Cue},
    ui_language::UiLang,
};
use anyhow::{Context, Result, ensure};
use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256};
use std::{fs, path::Path, sync::atomic::Ordering, time::Duration};
/// Identity used before source sidecars existed. Migration keeps old subtitle
/// caches readable after a reliable source is backfilled.
pub(crate) fn legacy_identity_key(video: &Path) -> Result<String> {
    if let Some(source) = crate::bilibili::source_identity(video) {
        return Ok(format!("video_subtitles_source_{source}"));
    }
    let path = video.canonicalize()?;
    let meta = fs::metadata(&path)?;
    Ok(format!(
        "video_subtitles_{}",
        hex::encode(Sha256::digest(
            format!("{}:{}:{:?}", path.display(), meta.len(), meta.modified()?).as_bytes()
        ))
    ))
}

pub(crate) fn path_identity_key(video: &Path) -> String {
    let path = match video.canonicalize() {
        Ok(path) => path,
        Err(_) => match (video.parent(), video.file_name()) {
            (Some(parent), Some(name)) => match parent.canonicalize() {
                Ok(parent) => parent.join(name),
                Err(_) => video.to_path_buf(),
            },
            _ => video.to_path_buf(),
        },
    };
    format!(
        "video_subtitles_path_{}",
        hex::encode(Sha256::digest(path.to_string_lossy().as_bytes()))
    )
}

pub(crate) fn identity_key(video: &Path) -> Result<String> {
    if let Some(source) = crate::video_source::identity_key(video) {
        return Ok(format!("video_subtitles_source_{source}"));
    }
    let path = video.canonicalize()?;
    let meta = fs::metadata(&path)?;
    Ok(format!(
        "video_subtitles_{}",
        hex::encode(Sha256::digest(
            format!("{}:{}:{:?}", path.display(), meta.len(), meta.modified()?).as_bytes()
        ))
    ))
}
pub fn active(cues: &[Cue], time: f64) -> Option<usize> {
    cues.iter().rposition(|c| time >= c.start && time < c.end)
}
/// Read the active subtitle cache for a video, accepting the pre-B legacy key
/// until every library has run its instance migration.
/// Read the active subtitle path inside an existing transaction.
/// Drop all v2 revisions/active pointers for one media path.
pub(crate) fn clear_v2_for_path(db: &rusqlite::Connection, video: &Path) -> Result<()> {
    let Some(identity) = crate::video_model::instance_identity_in(db, video)? else {
        return Ok(());
    };
    let Some(instance) = identity.strip_prefix("video_subtitles_instance_") else {
        return Ok(());
    };
    db.execute(
        "DELETE FROM app_settings WHERE key LIKE ?",
        rusqlite::params![format!("sub:v2:{instance}:%")],
    )?;
    Ok(())
}

/// Pre-captured subtitle cache keys for one or more video paths so clearing
/// still succeeds after the video files are deleted and the favorite is removed.
#[derive(Clone, Debug, Default)]
pub struct ClearPlan {
    exact_keys: std::collections::BTreeSet<String>,
    v2_prefixes: std::collections::BTreeSet<String>,
}

impl ClearPlan {
    pub(crate) fn add_instance(&mut self, instance: &str) {
        if instance.is_empty() {
            return;
        }
        self.exact_keys
            .insert(format!("video_subtitles_instance_{instance}"));
        self.v2_prefixes.insert(format!("sub:v2:{instance}:"));
    }

    pub(crate) fn matches_key(&self, key: &str) -> bool {
        self.exact_keys.contains(key)
            || self
                .v2_prefixes
                .iter()
                .any(|prefix| key.starts_with(prefix))
    }

    pub fn for_paths(lib: &Library, paths: &[std::path::PathBuf]) -> Result<Self> {
        let mut plan = Self::default();
        for path in paths {
            if let Some(identity) = crate::video_model::instance_identity(lib, path)? {
                if let Some(instance) = identity.strip_prefix("video_subtitles_instance_") {
                    plan.v2_prefixes.insert(format!("sub:v2:{instance}:"));
                }
                plan.exact_keys.insert(identity);
            }
            if let Ok(key) = identity_key(path) {
                plan.exact_keys.insert(key);
            }
            if let Ok(key) = legacy_identity_key(path) {
                plan.exact_keys.insert(key);
            }
            plan.exact_keys.insert(path_identity_key(path));
        }
        Ok(plan)
    }

    pub fn execute(&self, lib: &Library) -> Result<usize> {
        if self.exact_keys.is_empty() && self.v2_prefixes.is_empty() {
            return Ok(0);
        }
        let mut db = lib.db()?;
        let tx = db.transaction()?;
        let mut matched: Vec<(String, String)> = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for key in &self.exact_keys {
            if let Some(value) = tx
                .query_row(
                    "SELECT value FROM app_settings WHERE key=?",
                    rusqlite::params![key],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
                && seen.insert(key.clone())
            {
                matched.push((key.clone(), value));
            }
        }
        for prefix in &self.v2_prefixes {
            let mut stmt = tx.prepare("SELECT key, value FROM app_settings WHERE key LIKE ?")?;
            let rows = stmt
                .query_map(rusqlite::params![format!("{prefix}%")], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (key, value) in rows {
                if seen.insert(key.clone()) {
                    matched.push((key, value));
                }
            }
        }
        if matched.is_empty() {
            return Ok(0);
        }
        let mut candidate_files = std::collections::BTreeSet::new();
        for (key, value) in &matched {
            tx.execute(
                "DELETE FROM app_settings WHERE key=?",
                rusqlite::params![key],
            )?;
            if !value.is_empty() {
                candidate_files.insert(value.clone());
            }
        }
        let media_dir = lib.root.join("media");
        let mut files_to_remove = Vec::new();
        for value in candidate_files {
            let path = std::path::PathBuf::from(&value);
            let is_managed_srt = path.starts_with(&media_dir)
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("video-") && name.ends_with(".srt"));
            if !is_managed_srt {
                continue;
            }
            let refs: i64 = tx.query_row(
                "SELECT COUNT(*) FROM app_settings WHERE (key LIKE 'video_subtitles_%' OR key LIKE 'sub:v2:%') AND value=?",
                rusqlite::params![value],
                |row| row.get(0),
            )?;
            if refs == 0 {
                files_to_remove.push(path);
            }
        }
        tx.commit()?;
        for path in files_to_remove {
            let _ = fs::remove_file(path);
        }
        Ok(matched.len())
    }
}

pub(crate) fn setting_for_path(db: &rusqlite::Connection, video: &Path) -> Result<Option<String>> {
    if let Some(identity) = crate::video_model::instance_identity_in(db, video)?
        && let Some(instance) = identity.strip_prefix("video_subtitles_instance_")
    {
        let base = format!("sub:v2:{instance}");
        let active: String = db
            .query_row(
                "SELECT value FROM app_settings WHERE key=?",
                rusqlite::params![format!("{base}:active")],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_default();
        if !active.is_empty() {
            let value: String = db
                .query_row(
                    "SELECT value FROM app_settings WHERE key=?",
                    rusqlite::params![format!("{base}:{active}")],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or_default();
            if !value.is_empty() {
                return Ok(Some(value));
            }
        }
    }
    for key in [identity_key_in(db, video)?, identity_key(video)?] {
        let value: String = db
            .query_row(
                "SELECT value FROM app_settings WHERE key=?",
                rusqlite::params![key],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_default();
        if !value.is_empty() {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

pub(crate) fn setting_for(lib: &Library, video: &Path) -> Result<Option<String>> {
    if let Some((_, value)) = v2_active_value(lib, video)? {
        return Ok(Some(value));
    }
    let current = identity_key_for(lib, video)?;
    let value = lib.setting(&current)?;
    if !value.is_empty() {
        return Ok(Some(value));
    }
    if let Ok(legacy) = identity_key(video)
        && legacy != current
    {
        let value = lib.setting(&legacy)?;
        if !value.is_empty() {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

pub fn load(lib: &Library, video: &Path) -> Result<Vec<Cue>> {
    Ok(Snapshot::read(lib, video)?.cues)
}

/// Read-only single-connection batch loader for scanning many videos at once.
/// Preloads subtitle settings and `video_locations` into memory so videos
/// without subtitles skip in O(1) without repeated SQLite or disk lookups.
pub struct BatchReader {
    settings: std::collections::HashMap<String, String>,
    instances: std::collections::HashMap<String, String>,
    has_legacy_keys: bool,
}

impl BatchReader {
    pub fn open(lib: &Library) -> Result<Self> {
        let db = lib.db()?;
        let mut settings = std::collections::HashMap::new();
        {
            let mut stmt = db.prepare(
                "SELECT key, value FROM app_settings \
                 WHERE (key LIKE 'video_subtitles_%' OR key LIKE 'sub:v2:%') AND value <> ''",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (key, value) = row?;
                settings.insert(key, value);
            }
        }
        if settings.is_empty() {
            return Ok(Self {
                settings,
                instances: std::collections::HashMap::new(),
                has_legacy_keys: false,
            });
        }
        let has_legacy_keys = settings.keys().any(|key| {
            key.starts_with("video_subtitles_") && !key.starts_with("video_subtitles_instance_")
        });
        let mut instances = std::collections::HashMap::new();
        {
            let mut stmt = db.prepare(
                "SELECT device_path, instance_id FROM video_locations \
                 ORDER BY verified DESC, updated_ms DESC",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (device_path, instance_id) = row?;
                instances.entry(device_path).or_insert(instance_id);
            }
        }
        Ok(Self {
            settings,
            instances,
            has_legacy_keys,
        })
    }

    pub fn load(&self, lib: &Library, video: &Path) -> Result<Vec<Cue>> {
        if self.settings.is_empty() {
            return Ok(vec![]);
        }
        let normalized = video.canonicalize().unwrap_or_else(|_| video.to_path_buf());
        let instance = self
            .instances
            .get(normalized.to_string_lossy().as_ref())
            .or_else(|| self.instances.get(video.to_string_lossy().as_ref()));
        let mut revision: Option<&str> = None;
        if let Some(instance) = instance {
            let base = format!("sub:v2:{instance}");
            if let Some(active) = self.settings.get(&format!("{base}:active"))
                && let Some(value) = self.settings.get(&format!("{base}:{active}"))
            {
                revision = Some(value.as_str());
            }
            if revision.is_none()
                && let Some(value) = self
                    .settings
                    .get(&format!("video_subtitles_instance_{instance}"))
            {
                revision = Some(value.as_str());
            }
        }
        if revision.is_none() && self.has_legacy_keys {
            for old in [
                identity_key(video).ok(),
                legacy_identity_key(video).ok(),
                Some(path_identity_key(video)),
            ]
            .into_iter()
            .flatten()
            {
                if let Some(value) = self.settings.get(&old) {
                    revision = Some(value.as_str());
                    break;
                }
            }
        }
        let Some(revision) = revision else {
            return Ok(vec![]);
        };
        let bytes = cache_bytes(lib, revision)?;
        let cues = bytes
            .as_ref()
            .map(|bytes| {
                std::str::from_utf8(bytes).map(|body| subtitles::parse_saved(body, revision))
            })
            .transpose()?
            .unwrap_or_default();
        Ok(cues)
    }
}

fn track_revision(cues: &[Cue]) -> String {
    let mut canonical = String::new();
    for cue in cues {
        if let Some(track) = cue.track {
            canonical.push_str(&format!(
                "clarora:{}:{}\t",
                track.language.code(),
                track.source_lines
            ));
        }
        canonical.push_str(&format!("{:.3}\t{:.3}\t{}\n", cue.start, cue.end, cue.text));
    }
    hex::encode(Sha256::digest(canonical.as_bytes()))
}

fn v2_base(lib: &Library, video: &Path) -> Result<Option<String>> {
    Ok(crate::video_model::instance_identity(lib, video)?
        .and_then(|identity| {
            identity
                .strip_prefix("video_subtitles_instance_")
                .map(str::to_owned)
        })
        .map(|instance| format!("sub:v2:{instance}")))
}

fn v2_active_value(lib: &Library, video: &Path) -> Result<Option<(String, String)>> {
    let Some(base) = v2_base(lib, video)? else {
        return Ok(None);
    };
    let revision = lib.setting(&format!("{base}:active"))?;
    if revision.is_empty() {
        return Ok(None);
    }
    let value = lib.setting(&format!("{base}:{revision}"))?;
    if value.is_empty() {
        return Ok(None);
    }
    Ok(Some((format!("{base}:{revision}"), value)))
}

/// Copy path/legacy subtitle settings onto the video's current MediaInstance.
/// Sync can change the projected instance id after merge; without this bridge
/// the instance key lookup would silently lose an already-saved subtitle.
/// Write subtitle settings onto the final MediaInstance after a sync/merge has
/// finished mutating the typed projection.
pub fn write_instance_settings(lib: &Library, records: &[(String, String)]) -> Result<()> {
    for (video, subtitle) in records {
        if subtitle.is_empty() {
            continue;
        }
        let Some(identity) = crate::video_model::instance_identity(lib, Path::new(video))? else {
            continue;
        };
        lib.set_setting(&identity, subtitle)?;
    }
    Ok(())
}

pub fn migrate_path_subtitles(lib: &Library) -> Result<()> {
    let collection = crate::video_library::Collection::load(lib)?;
    for video in &collection.items {
        let paths = std::iter::once(&video.path).chain(
            video
                .series
                .iter()
                .flat_map(|series| series.parts.iter().filter_map(|part| part.path.as_ref())),
        );
        for path in paths {
            let Some(instance) = crate::video_model::instance_for_path(lib, path)? else {
                continue;
            };
            let new_key = format!("video_subtitles_instance_{instance}");
            if !lib.setting(&new_key)?.is_empty() {
                continue;
            }
            let keys = [identity_key(path).ok(), legacy_identity_key(path).ok()];
            let value = keys
                .into_iter()
                .flatten()
                .find_map(|key| lib.setting(&key).ok().filter(|value| !value.is_empty()));
            if let Some(value) = value {
                lib.set_setting(&new_key, &value)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn identity_key_in(db: &rusqlite::Connection, video: &Path) -> Result<String> {
    if let Some(identity) = crate::video_model::instance_identity_in(db, video)? {
        return Ok(identity);
    }
    identity_key(video)
}

pub(crate) fn identity_key_for(lib: &Library, video: &Path) -> Result<String> {
    if let Some(identity) = crate::video_model::instance_identity(lib, video)? {
        return Ok(identity);
    }
    identity_key(video)
}

fn cache_bytes(lib: &Library, saved: &str) -> Result<Option<Vec<u8>>> {
    if saved.is_empty() {
        return Ok(None);
    }
    let path = std::path::PathBuf::from(saved);
    ensure!(path.starts_with(lib.root.join("media")), "字幕缓存路径无效");
    if !path.is_file() {
        return Ok(None);
    }
    ensure!(
        fs::metadata(&path)?.len() <= 16 * 1024 * 1024,
        "字幕缓存超过16 MiB"
    );
    Ok(Some(fs::read(path)?))
}

struct Snapshot {
    identity: String,
    revision: String,
    bytes: Option<Vec<u8>>,
    cues: Vec<Cue>,
}
impl Snapshot {
    fn read(lib: &Library, video: &Path) -> Result<Self> {
        let mut identity = identity_key_for(lib, video)?;
        let mut revision = lib.setting(&identity)?;
        if let Some((v2_identity, v2_revision)) = v2_active_value(lib, video)? {
            identity = v2_identity;
            revision = v2_revision;
        }
        // Upgraded libraries may still only have the legacy source/path key.
        // Read it until the first save/migration copies it to the instance key.
        if revision.is_empty() {
            for old in [
                identity_key(video).ok(),
                legacy_identity_key(video).ok(),
                Some(path_identity_key(video)),
            ]
            .into_iter()
            .flatten()
            {
                if old == identity || lib.setting(&old)?.is_empty() {
                    continue;
                }
                identity = old;
                revision = lib.setting(&identity)?;
                break;
            }
        }
        let bytes = cache_bytes(lib, &revision)?;
        let cues = bytes
            .as_ref()
            .map(|bytes| {
                std::str::from_utf8(bytes).map(|body| subtitles::parse_saved(body, &revision))
            })
            .transpose()?
            .unwrap_or_default();
        Ok(Self {
            identity,
            revision,
            bytes,
            cues,
        })
    }
    fn read_instance(lib: &Library, video: &Path, instance: &str) -> Result<Self> {
        let base = format!("sub:v2:{instance}");
        let active: String = lib.setting(&format!("{base}:active"))?;
        let revision = if active.is_empty() {
            lib.setting(&format!("video_subtitles_instance_{instance}"))?
        } else {
            lib.setting(&format!("{base}:{active}"))?
        };
        let identity = if active.is_empty() {
            format!("video_subtitles_instance_{instance}")
        } else {
            format!("{base}:{active}")
        };
        let bytes = cache_bytes(lib, &revision)?;
        let cues = bytes
            .as_ref()
            .map(|bytes| {
                std::str::from_utf8(bytes).map(|body| subtitles::parse_saved(body, &revision))
            })
            .transpose()?
            .unwrap_or_default();
        let _ = video;
        Ok(Self {
            identity,
            revision,
            bytes,
            cues,
        })
    }
    fn matches_instance(&self, lib: &Library, video: &Path, instance: &str) -> Result<bool> {
        let current = Self::read_instance(lib, video, instance)?;
        Ok(current.identity == self.identity
            && current.revision == self.revision
            && current.bytes == self.bytes)
    }
    fn matches(&self, lib: &Library, video: &Path) -> Result<bool> {
        let current = identity_key_for(lib, video)?;
        let same_identity = v2_active_value(lib, video)?
            .is_some_and(|(key, revision)| key == self.identity && revision == self.revision)
            || current == self.identity
            || (lib.setting(&current)?.is_empty()
                && identity_key(video).ok().as_deref() == Some(self.identity.as_str()));
        Ok(same_identity
            && lib.setting(&self.identity)? == self.revision
            && cache_bytes(lib, &self.revision)? == self.bytes)
    }
}

/// Load cues for a specific task instance instead of whatever path currently
/// resolves to in the active collection.
pub fn load_for_instance(lib: &Library, video: &Path, instance: &str) -> Result<Vec<Cue>> {
    Ok(Snapshot::read_instance(lib, video, instance)?.cues)
}

pub fn has_translation_for_video(
    lib: &Library,
    video: &Path,
    target: crate::language::TargetLang,
) -> bool {
    Snapshot::read(lib, video)
        .is_ok_and(|snapshot| subtitles::has_translation(&snapshot.cues, target))
}

pub fn has_chinese(cues: &[Cue]) -> bool {
    cues.iter().any(|cue| cue.text.chars().any(|ch| matches!(ch, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{2fa1f}')))
}
pub fn save(lib: &Library, video: &Path, cues: &[Cue], cancel: &Cancel) -> Result<String> {
    save_inner(lib, video, cues, cancel, None, None)
}

/// Save a generated track directly to a task's captured instance binding.
pub fn save_for_instance(
    lib: &Library,
    video: &Path,
    cues: &[Cue],
    cancel: &Cancel,
    instance: &str,
    expected: &crate::video_model::TargetToken,
) -> Result<String> {
    save_inner(lib, video, cues, cancel, Some(instance), Some(expected))
}

// Settings triggers normally invalidate every path bound to the changed track.
// Temporarily detach just that binding inside the save transaction when the
// persisted original lines and time ranges are identical. Errors roll back both.
fn update_track_settings(
    tx: &rusqlite::Transaction<'_>,
    lib: &Library,
    setting: &str,
    cues: &[Cue],
    write: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let mut stmt = tx.prepare("SELECT path FROM skill_grammar_video_keys WHERE setting=?")?;
    let paths = stmt
        .query_map([setting], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if paths.is_empty() {
        return write();
    }
    let old = tx
        .query_row(
            "SELECT value FROM app_settings WHERE key=?",
            [setting],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    let Some(old) = old else {
        return write();
    };
    let Ok(Some(bytes)) = cache_bytes(lib, &old) else {
        return write();
    };
    let Ok(body) = std::str::from_utf8(&bytes) else {
        return write();
    };
    let originals = |items: &[Cue]| {
        items
            .iter()
            .filter_map(|cue| {
                let text = subtitles::languages(std::slice::from_ref(cue)).0;
                (!text.trim().is_empty()).then_some((cue.start, cue.end, text))
            })
            .collect::<Vec<_>>()
    };
    if originals(&subtitles::parse_saved(body, &old)) != originals(cues) {
        return write();
    }
    tx.execute(
        "DELETE FROM skill_grammar_video_keys WHERE setting=?",
        [setting],
    )?;
    write()?;
    for path in paths {
        tx.execute(
            "INSERT INTO skill_grammar_video_keys(setting,path) VALUES(?,?)",
            [setting, &path],
        )?;
    }
    Ok(())
}

fn save_inner(
    lib: &Library,
    video: &Path,
    cues: &[Cue],
    cancel: &Cancel,
    instance: Option<&str>,
    expected: Option<&crate::video_model::TargetToken>,
) -> Result<String> {
    ensure!(!cancel.load(Ordering::SeqCst), "已取消");
    ensure!(
        !cues.is_empty()
            && cues.iter().all(|c| c.start.is_finite()
                && c.end.is_finite()
                && c.start >= 0.
                && c.end > c.start
                && !c.text.trim().is_empty()),
        "没有有效的带时间轴字幕"
    );
    let key = instance
        .map(|instance| format!("video_subtitles_instance_{instance}"))
        .map(Ok)
        .unwrap_or_else(|| identity_key_for(lib, video))?;
    let base: Option<String> = match instance {
        Some(instance) => Some(format!("sub:v2:{instance}")),
        None => v2_base(lib, video)?,
    };
    let target = lib.root.join("media").join(format!("video-{}.srt", id()));
    let staged = lib
        .root
        .join("media")
        .join(format!(".pending-video-{}.srt", id()));
    fs::write(&staged, subtitles::srt(cues))?;
    let value = target.to_string_lossy().into_owned();
    let change = crate::backup::local_commit::FileChange {
        kind: crate::backup::local_commit::Kind::Create,
        target: target.clone(),
        staged: Some(staged.clone()),
        had_target: false,
    };
    let media_dir = lib.root.join("media");
    let mut stale_files: Vec<std::path::PathBuf> = Vec::new();
    let result = crate::backup::local_commit::commit(&lib.root, vec![change], |tx| {
        ensure!(!cancel.load(Ordering::SeqCst), "已取消");
        if let Some(expected) = expected {
            let current =
                crate::video_model::target_token_in(tx, &expected.favorite_id, &expected.part)?;
            ensure!(
                current.as_ref() == Some(expected),
                "TASK_STALE · 保存字幕时任务目标已变化"
            );
        }
        let mut previous_values = std::collections::BTreeSet::new();
        if let Some(old) = tx
            .query_row(
                "SELECT value FROM app_settings WHERE key=?",
                rusqlite::params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            && !old.is_empty()
            && old != value
        {
            previous_values.insert(old);
        }
        let v2_rev_key = base.as_ref().map(|base| {
            let revision = track_revision(cues);
            (
                format!("{base}:{revision}"),
                format!("{base}:active"),
                revision,
            )
        });
        if let Some((rev_key, _, _)) = &v2_rev_key
            && let Some(old) = tx
                .query_row(
                    "SELECT value FROM app_settings WHERE key=?",
                    rusqlite::params![rev_key],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
            && !old.is_empty()
            && old != value
        {
            previous_values.insert(old);
        }
        update_track_settings(tx, lib, &key, cues, || {
            tx.execute(
            "INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            rusqlite::params![key, value],
        )?;
            if let Some((rev_key, active_key, revision)) = &v2_rev_key {
                tx.execute(
                "INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                rusqlite::params![rev_key, value],
            )?;
                tx.execute(
                "INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                rusqlite::params![active_key, revision],
            )?;
            }
            Ok(())
        })?;
        stale_files.clear();
        for old in previous_values {
            let path = std::path::PathBuf::from(&old);
            let is_managed_srt = path.starts_with(&media_dir)
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("video-") && name.ends_with(".srt"));
            if !is_managed_srt {
                continue;
            }
            let refs: i64 = tx.query_row(
                "SELECT COUNT(*) FROM app_settings WHERE (key LIKE 'video_subtitles_%' OR key LIKE 'sub:v2:%') AND value=?",
                rusqlite::params![old],
                |row| row.get(0),
            )?;
            if refs == 0 {
                stale_files.push(path);
            }
        }
        Ok(())
    });
    if let Err(error) = result {
        let _ = fs::remove_file(&staged);
        return Err(error);
    }
    for path in stale_files {
        let _ = fs::remove_file(path);
    }
    Ok(target.to_string_lossy().into())
}
pub fn generate(lib: &Library, video: &Path, cancel: &Cancel) -> Result<(String, Vec<Cue>)> {
    generate_with_progress(lib, video, cancel, |_| {})
}
pub fn generate_with_progress(
    lib: &Library,
    video: &Path,
    cancel: &Cancel,
    progress: impl FnMut(&str),
) -> Result<(String, Vec<Cue>)> {
    generate_with_progress_model(lib, video, cancel, None, progress)
}

pub fn generate_with_progress_model(
    lib: &Library,
    video: &Path,
    cancel: &Cancel,
    model: Option<&str>,
    mut progress: impl FnMut(&str),
) -> Result<(String, Vec<Cue>)> {
    let cues = transcribe_with_progress_model(lib, video, cancel, model, &mut progress)?;
    progress("3/3 · 正在保存字幕");
    let path = save(lib, video, &cues, cancel)?;
    Ok((path, cues))
}

/// Transcribe without touching the subtitle cache. Background tasks call this,
/// re-check their TargetToken, and only then commit with `save`.
pub fn transcribe_with_progress_model(
    lib: &Library,
    video: &Path,
    cancel: &Cancel,
    model: Option<&str>,
    mut progress: impl FnMut(&str),
) -> Result<Vec<Cue>> {
    ensure!(!cancel.load(Ordering::SeqCst), "已取消");
    let identity = identity_key_for(lib, video)?;
    let audio = lib
        .root
        .join("media")
        .join(format!("video-asr-{}.mp3", id()));
    let result = (|| {
        progress("1/3 · 正在提取视频音轨");
        process::run_background(
            &process::tool("ffmpeg")?,
            &[
                "-y".into(),
                "-i".into(),
                video.to_string_lossy().into(),
                "-vn".into(),
                "-ac".into(),
                "1".into(),
                "-ar".into(),
                "16000".into(),
                "-c:a".into(),
                "libmp3lame".into(),
                "-b:a".into(),
                "64k".into(),
                audio.to_string_lossy().into(),
            ],
            cancel,
            Duration::from_secs(3600),
        )
        .context("视频音轨提取失败")?;
        progress("2/3 · 正在识别语音，长视频可能需要几分钟");
        let mut cues = ai::transcribe_with_model(lib, &audio, cancel, model)?;
        cues.sort_by(|a, b| a.start.total_cmp(&b.start));
        ensure!(
            identity_key_for(lib, video)? == identity,
            "转写期间视频文件已改变，请重新生成"
        );
        Ok(cues)
    })();
    let _ = fs::remove_file(audio);
    result
}

/// Extract original English lines, excluding any existing translation.
pub fn english_source(cues: &[Cue]) -> Result<Vec<Cue>> {
    let mut source = Vec::new();
    for (i, cue) in cues.iter().enumerate() {
        let text = cue.parts().0;
        if text.is_empty() {
            ensure!(
                cue.translation_language().is_some(),
                "第 {} 段没有独立英文原文，请先导入英文字幕",
                i + 1
            );
            continue;
        }
        ensure!(
            text.chars().any(|ch| ch.is_ascii_alphabetic()),
            "第 {} 段没有独立英文原文，请先导入英文字幕",
            i + 1
        );
        ensure!(
            text.chars().count() <= 8000,
            "第 {} 段字幕过长，请先分段",
            i + 1
        );
        source.push(Cue::with_parts(cue.start, cue.end, &text, "", None));
    }
    ensure!(!source.is_empty(), "请先导入或生成英文字幕");
    Ok(source)
}

/// Translate completely before replacing the video-bound cache. A competing
/// subtitle import invalidates this task's revision inside the SQLite transaction.
pub fn translate(
    lib: &Library,
    video: &Path,
    cues: &[Cue],
    cancel: &Cancel,
) -> Result<(String, Vec<Cue>)> {
    translate_with_progress(lib, video, cues, cancel, |_| {})
}
pub fn translate_with_progress(
    lib: &Library,
    video: &Path,
    cues: &[Cue],
    cancel: &Cancel,
    progress: impl FnMut(&str),
) -> Result<(String, Vec<Cue>)> {
    let snapshot = Snapshot::read(lib, video)?;
    ensure!(
        snapshot.cues.is_empty() || subtitles::srt(cues) == subtitles::srt(&snapshot.cues),
        "英文字幕已改变，请刷新后重新翻译"
    );
    translate_snapshot_with_target(
        lib,
        video,
        cues,
        cancel,
        progress,
        snapshot,
        TranslationSettings::from_library(lib),
        None,
        None,
        || Ok(()),
    )
}

#[derive(Clone, Copy)]
pub(crate) struct TranslationSettings {
    pub target: TargetLang,
    pub ui: UiLang,
}

impl TranslationSettings {
    pub fn from_library(lib: &Library) -> Self {
        Self {
            target: TargetLang::from_library(lib),
            ui: UiLang::from_library(lib),
        }
    }

    fn progress(self, done: usize, total: usize) -> String {
        let name = self.ui.translation_name(self.target);
        match self.ui {
            UiLang::Zh => format!("正在生成{name}字幕 · {done}/{total} 段"),
            UiLang::Es => format!("Generando subtítulos en {name} · {done}/{total}"),
        }
    }
}

/// Only translate an existing English cache. Any cue with a translation in the
/// target language skips the entire P.
/// The snapshot is captured before the language check, so a concurrent import
/// cannot be mistaken for the source that this task actually translated.
pub fn translate_cached_with_progress(
    lib: &Library,
    video: &Path,
    cancel: &Cancel,
    progress: impl FnMut(&str),
) -> Result<Option<(String, Vec<Cue>)>> {
    translate_cached_with_checkpoint(
        lib,
        video,
        TranslationSettings::from_library(lib),
        None,
        cancel,
        progress,
        || Ok(()),
    )
}

/// Foreground translation bound to a Task TargetToken; reads/writes the captured
/// instance and verifies the binding inside the save transaction.
pub fn translate_with_progress_for_target(
    lib: &Library,
    video: &Path,
    cues: &[Cue],
    cancel: &Cancel,
    expected: &crate::video_model::TargetToken,
    progress: impl FnMut(&str),
) -> Result<(String, Vec<Cue>)> {
    let snapshot = Snapshot::read_instance(lib, video, &expected.instance_id)?;
    ensure!(
        snapshot.cues.is_empty() || subtitles::srt(cues) == subtitles::srt(&snapshot.cues),
        "英文字幕已改变，请刷新后重新翻译"
    );
    translate_snapshot_with_target(
        lib,
        video,
        cues,
        cancel,
        progress,
        snapshot,
        TranslationSettings::from_library(lib),
        Some(&expected.instance_id),
        Some(expected),
        || {
            ensure!(
                crate::video_model::target_is_current(lib, expected),
                "TASK_STALE · 翻译目标已变化，结果未写回"
            );
            Ok(())
        },
    )
}

/// A batch supplies the language settings captured at startup. With a token,
/// read and write the task's captured instance and check it before saving.
pub(crate) fn translate_cached_with_checkpoint(
    lib: &Library,
    video: &Path,
    settings: TranslationSettings,
    expected: Option<&crate::video_model::TargetToken>,
    cancel: &Cancel,
    mut progress: impl FnMut(&str),
    before_save: impl FnOnce() -> Result<()>,
) -> Result<Option<(String, Vec<Cue>)>> {
    ensure!(!cancel.load(Ordering::SeqCst), "已取消");
    let instance = expected.map(|token| token.instance_id.as_str());
    let snapshot = match instance {
        Some(instance) => Snapshot::read_instance(lib, video, instance)?,
        None => Snapshot::read(lib, video)?,
    };
    ensure!(
        !snapshot.cues.is_empty(),
        "没有已保存的英文字幕，请先导入或生成英文字幕"
    );
    if subtitles::has_translation(&snapshot.cues, settings.target) {
        let name = settings.ui.translation_name(settings.target);
        let stage = match settings.ui {
            UiLang::Zh => format!("已有{name}字幕，跳过本P"),
            UiLang::Es => format!("Parte omitida. Ya tiene subtítulos en {name}."),
        };
        progress(&stage);
        return Ok(None);
    }
    let cues = snapshot.cues.clone();
    translate_snapshot_with_target(
        lib,
        video,
        &cues,
        cancel,
        progress,
        snapshot,
        settings,
        instance,
        expected,
        before_save,
    )
    .map(Some)
}

#[allow(clippy::too_many_arguments)]
fn translate_snapshot_with_target(
    lib: &Library,
    video: &Path,
    cues: &[Cue],
    cancel: &Cancel,
    mut progress: impl FnMut(&str),
    snapshot: Snapshot,
    settings: TranslationSettings,
    instance: Option<&str>,
    expected: Option<&crate::video_model::TargetToken>,
    before_save: impl FnOnce() -> Result<()>,
) -> Result<(String, Vec<Cue>)> {
    use rusqlite::OptionalExtension;
    ensure!(!cancel.load(Ordering::SeqCst), "已取消");
    let identity = &snapshot.identity;
    let revision = &snapshot.revision;
    let target = settings.target;
    let source = english_source(cues)?;
    let mut translated = Vec::with_capacity(source.len());
    let mut offset = 0;
    progress(&settings.progress(0, source.len()));
    while offset < source.len() {
        ensure!(!cancel.load(Ordering::SeqCst), "已取消");
        ensure!(
            match instance {
                Some(instance) => snapshot.matches_instance(lib, video, instance)?,
                None => snapshot.matches(lib, video)?,
            },
            "视频或英文字幕已改变，请重新生成译文"
        );
        let mut end = offset;
        let mut chars = 0;
        while end < source.len() && end - offset < 32 {
            let count = source[end].text.chars().count();
            if end > offset && chars + count > 8000 {
                break;
            }
            chars += count;
            end += 1;
        }
        let batch = ai::translate_to(lib, &source[offset..end], target, cancel)?;
        ensure!(
            batch.iter().zip(&source[offset..end]).all(|(c, original)| {
                let translated_line = c.parts().1;
                !translated_line.trim().is_empty()
                    && target.validate(&original.text, &translated_line).is_ok()
            }),
            "模型未返回有效译文，原字幕未覆盖"
        );
        translated.extend(batch);
        offset = end;
        progress(&settings.progress(offset, source.len()));
    }
    ensure!(!cancel.load(Ordering::SeqCst), "已取消");
    ensure!(
        match instance {
            Some(instance) => snapshot.matches_instance(lib, video, instance)?,
            None => snapshot.matches(lib, video)?,
        },
        "视频或英文字幕已改变，未覆盖较新的字幕"
    );
    before_save()?;
    translated.extend(
        cues.iter()
            .filter(|cue| cue.translation_language() == Some(target) && cue.parts().0.is_empty())
            .cloned(),
    );
    translated.sort_by(|a, b| a.start.total_cmp(&b.start));
    progress(
        settings
            .ui
            .text("正在保存双语字幕", "Guardando los subtítulos bilingües…"),
    );
    let path = lib
        .root
        .join("media")
        .join(format!("video-{}-{}.srt", id(), target.code()));
    let staged =
        lib.root
            .join("media")
            .join(format!(".pending-video-{}-{}.srt", id(), target.code()));
    fs::write(&staged, subtitles::srt(&translated))?;
    let base_override: Option<String> = match instance {
        Some(instance) => Some(format!("sub:v2:{instance}")),
        None => v2_base(lib, video)?,
    };
    let instance_override = match instance {
        Some(instance) => format!("video_subtitles_instance_{instance}"),
        None => identity_key_for(lib, video)?,
    };
    let change = crate::backup::local_commit::FileChange {
        kind: crate::backup::local_commit::Kind::Create,
        target: path.clone(),
        staged: Some(staged.clone()),
        had_target: false,
    };
    let saved = crate::backup::local_commit::commit(&lib.root, vec![change], |tx| {
        if let Some(expected) = expected {
            let current =
                crate::video_model::target_token_in(tx, &expected.favorite_id, &expected.part)?;
            ensure!(
                current.as_ref() == Some(expected),
                "TASK_STALE · 保存译文时任务目标已变化"
            );
        }
        if let Some(base) = &base_override {
            let active: String = tx
                .query_row(
                    "SELECT value FROM app_settings WHERE key=?",
                    [format!("{base}:active")],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or_default();
            if !active.is_empty() && format!("{base}:{active}") != *identity {
                anyhow::bail!("英文字幕活动修订已改变，未覆盖较新的字幕");
            }
        }
        let current = tx
            .query_row(
                "SELECT value FROM app_settings WHERE key=?",
                [identity],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .unwrap_or_default();
        if let Some((base, _)) = identity.rsplit_once(':')
            && identity.starts_with("sub:v2:")
        {
            let active: String = tx
                .query_row(
                    "SELECT value FROM app_settings WHERE key=?",
                    [format!("{base}:active")],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or_default();
            ensure!(
                format!("{base}:{active}") == *identity,
                "英文字幕活动修订已改变，未覆盖较新的字幕"
            );
        }
        ensure!(
            current == *revision && cache_bytes(lib, revision)? == snapshot.bytes,
            "英文字幕已替换，未覆盖较新的字幕"
        );
        ensure!(!cancel.load(Ordering::SeqCst), "已取消");
        update_track_settings(tx, lib, &instance_override, &translated, || {
            if base_override.is_none() {
                tx.execute("INSERT INTO app_settings(key,value) VALUES (?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",rusqlite::params![identity,path.to_string_lossy()])?;
            }
            if instance_override != *identity {
                tx.execute("INSERT INTO app_settings(key,value) VALUES (?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",rusqlite::params![instance_override,path.to_string_lossy()])?;
            }
            if let Some(base) = &base_override {
                let revision = track_revision(&translated);
                tx.execute("INSERT INTO app_settings(key,value) VALUES (?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value", rusqlite::params![format!("{base}:{revision}"), path.to_string_lossy()])?;
                tx.execute("INSERT INTO app_settings(key,value) VALUES (?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value", rusqlite::params![format!("{base}:active"), revision])?;
            }
            Ok(())
        })
    });
    if let Err(error) = saved {
        let _ = fs::remove_file(&staged);
        return Err(error);
    }
    Ok((path.to_string_lossy().into_owned(), translated))
}
