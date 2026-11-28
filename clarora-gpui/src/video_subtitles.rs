//! Video-bound ASR subtitles, independent of listening-library selection.
use crate::{
    ai,
    data::{Library, id},
    process::{self, Cancel},
    subtitles::{self, Cue},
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

fn track_revision(cues: &[Cue]) -> String {
    let mut canonical = String::new();
    for cue in cues {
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
        if revision.is_empty() {
            eprintln!(
                "SUBREAD empty video={} identity={} source={:?} legacy={:?} pathkey={}",
                video.display(),
                identity,
                identity_key(video).ok(),
                legacy_identity_key(video).ok(),
                path_identity_key(video)
            );
        }
        let bytes = cache_bytes(lib, &revision)?;
        let cues = bytes
            .as_ref()
            .map(|bytes| std::str::from_utf8(bytes).map(subtitles::parse))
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
            .map(|bytes| std::str::from_utf8(bytes).map(subtitles::parse))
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
        tx.execute(
            "INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            rusqlite::params![key, value],
        )?;
        if let Some(base) = &base {
            let revision = track_revision(cues);
            tx.execute(
                "INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                rusqlite::params![format!("{base}:{revision}"), value],
            )?;
            tx.execute(
                "INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                rusqlite::params![format!("{base}:active"), revision],
            )?;
        }
        Ok(())
    });
    if let Err(error) = result {
        let _ = fs::remove_file(&staged);
        return Err(error);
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
        process::run(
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

/// Extract original English lines, excluding any existing Chinese translation.
pub fn english_source(cues: &[Cue]) -> Result<Vec<Cue>> {
    ensure!(!cues.is_empty(), "请先导入或生成英文字幕");
    cues.iter()
        .enumerate()
        .map(|(i, c)| {
            let text = c
                .text
                .lines()
                .filter(|s| {
                    s.chars().any(|ch| ch.is_ascii_alphabetic())
                        && !s.chars().any(|ch| ('\u{3400}'..='\u{9fff}').contains(&ch))
                })
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            ensure!(
                !text.is_empty(),
                "第 {} 段没有独立英文原文，请先导入英文字幕",
                i + 1
            );
            ensure!(
                text.chars().count() <= 8000,
                "第 {} 段字幕过长，请先分段",
                i + 1
            );
            Ok(Cue {
                start: c.start,
                end: c.end,
                text,
            })
        })
        .collect()
}

/// Extract the original English lines for a target language. Existing
/// en+es files keep the first line as source; en+zh drops the Chinese lines.
pub fn english_source_for(cues: &[Cue], target: crate::language::TargetLang) -> Result<Vec<Cue>> {
    ensure!(!cues.is_empty(), "请先导入或生成英文字幕");
    cues.iter()
        .enumerate()
        .map(|(i, c)| {
            let text = target.source_text(&c.text);
            ensure!(
                !text.trim().is_empty(),
                "第 {} 段没有独立英文原文，请先导入英文字幕",
                i + 1
            );
            ensure!(
                text.chars().count() <= 8000,
                "第 {} 段字幕过长，请先分段",
                i + 1
            );
            Ok(Cue {
                start: c.start,
                end: c.end,
                text,
            })
        })
        .collect()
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
    translate_snapshot(lib, video, cues, cancel, progress, snapshot)
}

/// Only translate an existing English cache. Any Chinese cue skips the entire P.
/// The snapshot is captured before the language check, so a concurrent import
/// cannot be mistaken for the source that this task actually translated.
pub fn translate_cached_with_progress(
    lib: &Library,
    video: &Path,
    cancel: &Cancel,
    mut progress: impl FnMut(&str),
) -> Result<Option<(String, Vec<Cue>)>> {
    ensure!(!cancel.load(Ordering::SeqCst), "已取消");
    let snapshot = Snapshot::read(lib, video)?;
    ensure!(
        !snapshot.cues.is_empty(),
        "没有已保存的英文字幕，请先导入或生成英文字幕"
    );
    let target = crate::language::TargetLang::from_library(lib);
    let already_translated = match target {
        crate::language::TargetLang::Zh => has_chinese(&snapshot.cues),
        crate::language::TargetLang::Es => snapshot.cues.iter().all(|cue| {
            let source = target.source_text(&cue.text);
            target.has_translation(&cue.text, &source)
        }),
    };
    if already_translated {
        progress("已有目标语言字幕，跳过本P");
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
        target,
        None,
        None,
        || Ok(()),
    )
    .map(Some)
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
    let target = crate::language::TargetLang::from_library(lib);
    translate_snapshot_with_target(
        lib,
        video,
        cues,
        cancel,
        progress,
        snapshot,
        target,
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

/// Like `translate_cached_with_progress`, but runs `before_save` after the
/// translation is complete and before the cache/DB is replaced. Background jobs
/// use it to re-check their TargetToken without leaving a stale write behind.
pub fn translate_cached_with_checkpoint(
    lib: &Library,
    video: &Path,
    cancel: &Cancel,
    progress: impl FnMut(&str),
    before_save: impl FnOnce() -> Result<()>,
) -> Result<Option<(String, Vec<Cue>)>> {
    translate_cached_with_checkpoint_inner(lib, video, None, None, cancel, progress, before_save)
}

/// Translation variant that writes into the task's captured instance.
pub fn translate_cached_with_checkpoint_for_instance(
    lib: &Library,
    video: &Path,
    instance: &str,
    expected: &crate::video_model::TargetToken,
    cancel: &Cancel,
    progress: impl FnMut(&str),
    before_save: impl FnOnce() -> Result<()>,
) -> Result<Option<(String, Vec<Cue>)>> {
    translate_cached_with_checkpoint_inner(
        lib,
        video,
        Some(instance),
        Some(expected),
        cancel,
        progress,
        before_save,
    )
}

fn translate_cached_with_checkpoint_inner(
    lib: &Library,
    video: &Path,
    instance: Option<&str>,
    expected: Option<&crate::video_model::TargetToken>,
    cancel: &Cancel,
    mut progress: impl FnMut(&str),
    before_save: impl FnOnce() -> Result<()>,
) -> Result<Option<(String, Vec<Cue>)>> {
    ensure!(!cancel.load(Ordering::SeqCst), "已取消");
    let snapshot = match instance {
        Some(instance) => Snapshot::read_instance(lib, video, instance)?,
        None => Snapshot::read(lib, video)?,
    };
    ensure!(
        !snapshot.cues.is_empty(),
        "没有已保存的英文字幕，请先导入或生成英文字幕"
    );
    let target = crate::language::TargetLang::from_library(lib);
    let already_translated = match target {
        crate::language::TargetLang::Zh => has_chinese(&snapshot.cues),
        crate::language::TargetLang::Es => snapshot.cues.iter().all(|cue| {
            let source = target.source_text(&cue.text);
            target.has_translation(&cue.text, &source)
        }),
    };
    if already_translated {
        progress("已有目标语言字幕，跳过本P");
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
        target,
        instance,
        expected,
        before_save,
    )
    .map(Some)
}

fn translate_snapshot(
    lib: &Library,
    video: &Path,
    cues: &[Cue],
    cancel: &Cancel,
    progress: impl FnMut(&str),
    snapshot: Snapshot,
) -> Result<(String, Vec<Cue>)> {
    let target = crate::language::TargetLang::from_library(lib);
    translate_snapshot_with_target(
        lib,
        video,
        cues,
        cancel,
        progress,
        snapshot,
        target,
        None,
        None,
        || Ok(()),
    )
}

#[allow(clippy::too_many_arguments)]
fn translate_snapshot_with_target(
    lib: &Library,
    video: &Path,
    cues: &[Cue],
    cancel: &Cancel,
    mut progress: impl FnMut(&str),
    snapshot: Snapshot,
    target: crate::language::TargetLang,
    instance: Option<&str>,
    expected: Option<&crate::video_model::TargetToken>,
    before_save: impl FnOnce() -> Result<()>,
) -> Result<(String, Vec<Cue>)> {
    use rusqlite::OptionalExtension;
    ensure!(!cancel.load(Ordering::SeqCst), "已取消");
    let identity = &snapshot.identity;
    let revision = &snapshot.revision;
    let source = english_source_for(cues, target)?;
    let mut translated = Vec::with_capacity(source.len());
    let mut offset = 0;
    progress(&format!(
        "正在生成{}字幕 · 0/{} 段",
        target.label(),
        source.len()
    ));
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
                let translated_line = target.translation_line(&c.text);
                !translated_line.trim().is_empty()
                    && target.validate(&original.text, &translated_line).is_ok()
            }),
            "模型未返回有效译文，原字幕未覆盖"
        );
        translated.extend(batch);
        offset = end;
        progress(&format!(
            "正在生成{}字幕 · {offset}/{} 段",
            target.label(),
            source.len()
        ));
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
    progress("正在保存双语字幕");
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
    });
    if let Err(error) = saved {
        let _ = fs::remove_file(&staged);
        return Err(error);
    }
    Ok((path.to_string_lossy().into_owned(), translated))
}
