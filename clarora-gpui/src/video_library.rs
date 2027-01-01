//! Persistent video bookmarks, independent of the transient player and recent-file order.
use crate::{
    bilibili,
    data::{Library, id},
    video_progress, video_source,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
pub(crate) const FAVORITES_KEY: &str = "video_favorites_v1";
pub(crate) const GROUPS_KEY: &str = "video_groups_v1";
/// Pseudo group used only by the collection filter; never stored on a video.
pub const UNGROUPED: &str = "__ungrouped__";
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Video {
    pub id: String,
    pub path: PathBuf,
    pub title: String,
    pub series: Option<bilibili::Series>,
    /// Stable source used for light backups and on-demand re-download.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<video_source::Origin>,
    /// True when the user explicitly linked a local file because the online
    /// source is unavailable or the download failed. Such media must survive
    /// light backups even though its origin looks re-downloadable.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_local: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Collection {
    version: u8,
    pub items: Vec<Video>,
    pub selected: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
}
#[derive(Serialize, Deserialize)]
struct Groups {
    names: Vec<String>,
    assignments: BTreeMap<String, String>,
}
impl Default for Collection {
    fn default() -> Self {
        Self {
            version: 1,
            items: vec![],
            selected: None,
            groups: vec![],
        }
    }
}
fn normalized(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}
fn media_path_matches(stored: &Path, path: &Path) -> bool {
    video_progress::same_media_path(stored, path) || normalized(stored) == normalized(path)
}
/// Concrete location currently bound to one media instance, if the typed graph
/// still knows where it lives.
fn instance_location(lib: &Library, instance_id: &str) -> Option<PathBuf> {
    lib.rows(
        "SELECT device_path FROM video_locations WHERE instance_id=? ORDER BY available DESC, verified DESC, updated_ms DESC LIMIT 1",
        &[instance_id.to_string().into()],
    )
    .ok()?
    .first()
    .map(|row| PathBuf::from(crate::data::text(row, "device_path")))
    .filter(|path| !path.as_os_str().is_empty())
}
fn usable_media(path: &Path) -> bool {
    path.is_file() && std::fs::metadata(path).is_ok_and(|meta| meta.len() > 0)
}
pub(crate) fn protected_media_conflict(left: &Path, right: &Path) -> bool {
    if normalized(left) == normalized(right) || !usable_media(left) || !usable_media(right) {
        return false;
    }
    match (media_digest(left), media_digest(right)) {
        (Some(left), Some(right)) => left != right,
        // Unknown content must not be silently collapsed.
        _ => true,
    }
}

pub(crate) fn protected_series_conflict(left: &bilibili::Series, right: &bilibili::Series) -> bool {
    left.parts.iter().any(|left_part| {
        right
            .parts
            .iter()
            .find(|right_part| right_part.number == left_part.number)
            .is_some_and(|right_part| match (&left_part.path, &right_part.path) {
                (Some(left), Some(right)) => protected_media_conflict(left, right),
                _ => false,
            })
    })
}

fn media_digest(path: &Path) -> Option<Vec<u8>> {
    use sha2::{Digest, Sha256};
    let mut file = std::fs::File::open(path).ok()?;
    let mut digest = Sha256::new();
    std::io::copy(&mut file, &mut digest).ok()?;
    Some(digest.finalize().to_vec())
}
fn sha256_hex(value: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(value.as_bytes()))
}

fn legacy_video_identity(path: &Path) -> Option<String> {
    if crate::bilibili::source_identity(path).is_some() {
        return None;
    }
    let path = path.canonicalize().ok()?;
    let meta = std::fs::metadata(&path).ok()?;
    Some(format!(
        "{}:{}:{:?}",
        path.display(),
        meta.len(),
        meta.modified().ok()?
    ))
}

fn legacy_cues(lib: &Library, path: &Path) -> Option<Vec<crate::subtitles::Cue>> {
    let key = crate::video_subtitles::legacy_identity_key(path).ok()?;
    let value = lib.setting(&key).ok()?;
    if value.is_empty() {
        return None;
    }
    let text = std::fs::read_to_string(value).ok()?;
    Some(crate::subtitles::parse(&text))
}

/// Result of stamping one media file: `(old_context, new_context)` pairs for
/// legacy per-device video Q&A conversations that must follow the new identity.
#[allow(dead_code)]
fn migrate_stamped_media(
    lib: &Library,
    path: &Path,
    origin: &video_source::Origin,
) -> Vec<(String, String)> {
    let had_sidecar = video_source::Origin::read_sidecar(path).is_some();
    let old_subtitle_key = if had_sidecar {
        None
    } else {
        crate::video_subtitles::legacy_identity_key(path).ok()
    };
    let old_identity = if had_sidecar {
        None
    } else {
        legacy_video_identity(path)
    };
    let old_filename = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    let cues = old_subtitle_key
        .as_ref()
        .and_then(|_| legacy_cues(lib, path));
    let new_filename = if origin.platform == video_source::Platform::Bilibili {
        old_filename.clone()
    } else {
        Some(format!("{} · {}", origin.platform.label(), origin.id))
    };
    // A pre-existing file at the origin's canonical stable slot proves nothing;
    // never stamp it just because a favorite points there. The UI/download path
    // must verify or replace it first.
    let pending_slot = path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with(".pending-"));
    let stale_slot = path.is_file()
        && (pending_slot
            || origin
                .restore_path(lib)
                .is_ok_and(|stable| normalized(&stable) == normalized(path)))
        && !video_source::media_matches_origin(path, origin)
        // One-time compatibility migration of this app's own canonical
        // bilibili cache path (never user-linked files).
        && !(origin.platform == video_source::Platform::Bilibili
            && crate::bilibili::source_identity(path)
                .is_some_and(|key| key == origin.source_key())
            && path.starts_with(&lib.root)
            && video_source::Origin::read_sidecar(path).is_none());
    if stale_slot {
        return Vec::new();
    }
    // Read-only migration must not write evidence; explicit download/restore
    // completion owns stamping after byte verification.
    let mut contexts = Vec::new();
    if let Some(old) = old_subtitle_key
        && let Ok(new) = crate::video_subtitles::identity_key(path)
        && old != new
        && let Ok(value) = lib.setting(&old)
        && !value.is_empty()
        && lib.setting(&new).is_ok_and(|existing| existing.is_empty())
    {
        let _ = lib.set_setting(&new, &value);
    }
    if let (Some(old_identity), Some(old_filename), Some(new_filename), Some(cues)) =
        (old_identity, old_filename, new_filename, cues)
        && let Some(new_identity) = crate::video_source::qa_identity(path)
    {
        let mut pairs = BTreeMap::new();
        let scopes = std::iter::once(crate::video_qa::Scope::All)
            .chain((0..cues.len()).map(crate::video_qa::Scope::Cue));
        for scope in scopes {
            let old_key = crate::video_qa::material_key_for(
                &old_identity,
                &old_filename,
                &cues,
                scope,
                0.,
                "",
            );
            let new_key = crate::video_qa::material_key_for(
                &new_identity,
                &new_filename,
                &cues,
                scope,
                0.,
                "",
            );
            if let (Ok(old_key), Ok(new_key)) = (old_key, new_key)
                && old_key != new_key
            {
                pairs.insert(
                    sha256_hex(&format!("video:{old_key}")),
                    sha256_hex(&format!("video:{new_key}")),
                );
            }
        }
        contexts.extend(pairs);
    }
    contexts
}

#[allow(dead_code)]
fn migrate_qa_contexts(lib: &Library, pairs: &[(String, String)]) -> Result<()> {
    if pairs.is_empty() {
        return Ok(());
    }
    use rusqlite::OptionalExtension;
    let mapping: BTreeMap<&str, &str> = pairs
        .iter()
        .map(|(old, new)| (old.as_str(), new.as_str()))
        .collect();
    let mut db = lib.db()?;
    let tx = db.transaction()?;
    let rows = {
        let mut statement = tx.prepare("SELECT id,payload FROM ai_records WHERE kind='chat'")?;
        statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (id, payload) in rows {
        let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&payload) else {
            continue;
        };
        let Some(context) = value["context"].as_str() else {
            continue;
        };
        let Some(new_context) = mapping.get(context) else {
            continue;
        };
        value["context"] = serde_json::json!(new_context);
        tx.execute(
            "UPDATE ai_records SET payload=? WHERE id=?",
            rusqlite::params![value.to_string(), id],
        )?;
    }
    for (old, new) in pairs {
        let old_key = format!("chat_draft_{old}");
        let new_key = format!("chat_draft_{new}");
        let value: Option<String> = tx
            .query_row(
                "SELECT value FROM app_settings WHERE key=?",
                [&old_key],
                |row| row.get(0),
            )
            .optional()?;
        let Some(value) = value.filter(|value| !value.is_empty()) else {
            continue;
        };
        let existing: Option<String> = tx
            .query_row(
                "SELECT value FROM app_settings WHERE key=?",
                [&new_key],
                |row| row.get(0),
            )
            .optional()?;
        if existing.is_none_or(|value| value.is_empty()) {
            tx.execute(
                "INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                rusqlite::params![new_key, value],
            )?;
        }
        tx.execute("DELETE FROM app_settings WHERE key=?", [&old_key])?;
    }
    tx.commit()?;
    Ok(())
}

impl Collection {
    pub(crate) fn saved_settings(db: &rusqlite::Connection) -> Result<BTreeMap<String, String>> {
        let mut query = db.prepare("SELECT key,value FROM app_settings WHERE key IN (?,?)")?;
        Ok(query
            .query_map([FAVORITES_KEY, GROUPS_KEY], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn from_settings(settings: &BTreeMap<String, String>) -> Result<Option<Self>> {
        let Some(value) = settings
            .get(FAVORITES_KEY)
            .filter(|value| !value.is_empty())
        else {
            return Ok(None);
        };
        let mut collection: Self =
            serde_json::from_str(value).context("视频收藏数据损坏，请保留资料目录后修复")?;
        // Old versions rewrite the favorites JSON. Keep group membership in its own setting.
        if let Some(value) = settings.get(GROUPS_KEY) {
            let mut groups: Groups = serde_json::from_str(value).context("视频分组数据损坏")?;
            collection.groups = groups.names;
            for video in &mut collection.items {
                video.group = groups.assignments.remove(&video.id).unwrap_or_default();
            }
        }
        collection.sync_groups();
        collection.validate()?;
        Ok(Some(collection))
    }

    /// Read-only view for snapshots: infer legacy origins in memory but do not
    /// dedupe, migrate external rows, or persist the collection.
    pub fn load_read_only(lib: &Library) -> Result<Self> {
        if let Some(mut projected) = crate::video_model::projection(lib)? {
            projected.sync_groups();
            return Ok(projected);
        }
        let settings = Self::saved_settings(&lib.db()?)?;
        if let Some(mut c) = Self::from_settings(&settings)? {
            c.group_parts();
            c.sync_groups();
            c.backfill_origins(lib)?;
            return Ok(c);
        }
        let legacy = lib.setting("recent_videos")?;
        let paths: Vec<PathBuf> = if legacy.is_empty() {
            vec![]
        } else {
            serde_json::from_str(&legacy).context("旧视频列表损坏，未覆盖")?
        };
        let series = bilibili::Series::load(lib).ok().flatten();
        let mut c = Self::default();
        for path in paths {
            ensure!(path.is_absolute(), "旧视频路径不是绝对路径");
            if c.items
                .iter()
                .any(|v| normalized(&v.path) == normalized(&path))
            {
                continue;
            }
            let associated = series
                .as_ref()
                .filter(|s| {
                    s.parts.iter().any(|p| {
                        p.path
                            .as_ref()
                            .is_some_and(|p| normalized(p) == normalized(&path))
                    })
                })
                .cloned();
            c.items.push(Video {
                id: id(),
                title: title(&path, associated.as_ref()),
                path,
                series: associated,
                origin: None,
                keep_local: false,
                group: String::new(),
            });
        }
        c.group_parts();
        c.backfill_origins(lib)?;
        Ok(c)
    }

    pub fn load(lib: &Library) -> Result<Self> {
        if let Some(mut projected) = crate::video_model::projection(lib)? {
            projected.sync_groups();
            return Ok(projected);
        }
        let settings = Self::saved_settings(&lib.db()?)?;
        if let Some(mut c) = Self::from_settings(&settings)? {
            let before = serde_json::to_string(&c)?;
            c.group_parts();
            c.sync_groups();
            c.backfill_origins(lib)?;
            if crate::video_model::has_legacy_migration(lib) {
                // B2 migrated the raw pre-dedupe favorites. Do not collapse
                // independent same-source favorites during read projection.
            } else {
                c.dedupe_source_duplicates(lib)?;
                if !settings.contains_key(GROUPS_KEY) || serde_json::to_string(&c)? != before {
                    c.save(lib)?;
                }
            }
            return Ok(c);
        }
        let legacy = lib.setting("recent_videos")?;
        let paths: Vec<PathBuf> = if legacy.is_empty() {
            vec![]
        } else {
            serde_json::from_str(&legacy).context("旧视频列表损坏，未覆盖")?
        };
        let series = bilibili::Series::load(lib).ok().flatten();
        let mut c = Self::default();
        // Old recents may refer to missing files. Keep them visible and removable.
        for path in paths {
            ensure!(path.is_absolute(), "旧视频路径不是绝对路径");
            if c.items
                .iter()
                .any(|v| normalized(&v.path) == normalized(&path))
            {
                continue;
            }
            let associated = series
                .as_ref()
                .filter(|s| {
                    s.parts.iter().any(|p| {
                        p.path
                            .as_ref()
                            .is_some_and(|p| normalized(p) == normalized(&path))
                    })
                })
                .cloned();
            c.items.push(Video {
                id: id(),
                title: title(&path, associated.as_ref()),
                path,
                series: associated,
                origin: None,
                keep_local: false,
                group: String::new(),
            });
        }
        c.selected = c
            .items
            .iter()
            .find(|v| v.path.is_file())
            .map(|v| v.id.clone());
        c.group_parts();
        c.backfill_origins(lib)?;
        c.dedupe_source_duplicates(lib)?;
        c.save(lib)?;
        Ok(c)
    }
    /// Add source metadata only when the old library still proves it: a bilibili
    /// series keeps its part identity, and external downloads are accepted only
    /// when the cache directory name hashes to a candidate canonical URL.
    /// Unknown local files intentionally remain full-backup entries.
    fn backfill_origins(&mut self, _lib: &Library) -> Result<()> {
        for video in &mut self.items {
            if video.origin.is_none() {
                video.origin = video
                    .series
                    .as_ref()
                    .and_then(|series| {
                        let index = series
                            .parts
                            .iter()
                            .position(|part| {
                                part.path
                                    .as_ref()
                                    .is_some_and(|path| normalized(path) == normalized(&video.path))
                            })
                            .or(series.current)
                            .unwrap_or(series.requested);
                        video_source::Origin::from_bilibili_series(series, index).ok()
                    })
                    .or_else(|| video_source::Origin::from_cached_path(&video.path));
            }
            if let Some(origin) = &mut video.origin
                && crate::video_source::Origin::read_sidecar(&video.path).is_some_and(|existing| {
                    existing.source_key() == origin.source_key() && existing.requires_credentials
                })
            {
                origin.requires_credentials = true;
            }
        }
        Ok(())
    }
    /// Merge legacy favorites that point at the same online source through
    /// different URLs/paths. Without this, a light backup would project both
    /// entries onto one source reference and restore would reject the archive.
    fn dedupe_source_duplicates(&mut self, lib: &Library) -> Result<bool> {
        let (ids, _) = self.merge_source_duplicates(Some(lib), false)?;
        Ok(!ids.is_empty())
    }

    /// In-memory variant used by sync before the collection is written. Returns
    /// favorite-id and media-path maps so callers can migrate dependent data.
    pub(crate) fn merge_duplicate_sources_in_memory(
        &mut self,
    ) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
        let (ids, paths) = self
            .merge_source_duplicates(None, false)
            .unwrap_or_default();
        (
            ids,
            paths
                .into_iter()
                .map(|(old, new)| {
                    (
                        old.to_string_lossy().into_owned(),
                        new.to_string_lossy().into_owned(),
                    )
                })
                .collect(),
        )
    }

    /// Sync apply sees attachment references before they are materialized; two
    /// protected originals with distinct refs must not be folded blindly.
    pub(crate) fn merge_duplicate_sources_in_memory_preserving_protected(
        &mut self,
    ) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
        let (ids, paths) = self.merge_source_duplicates(None, true).unwrap_or_default();
        (
            ids,
            paths
                .into_iter()
                .map(|(old, new)| {
                    (
                        old.to_string_lossy().into_owned(),
                        new.to_string_lossy().into_owned(),
                    )
                })
                .collect(),
        )
    }

    fn source_duplicate_merges(&self, preserve_unresolved_protected: bool) -> Vec<(usize, usize)> {
        let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (index, video) in self.items.iter().enumerate() {
            if video.series.is_some() {
                continue;
            }
            let Some(origin) = &video.origin else {
                continue;
            };
            if origin.platform == video_source::Platform::Bilibili {
                continue;
            }
            groups.entry(origin.source_key()).or_default().push(index);
        }
        let mut merges = Vec::new();
        for indexes in groups.values() {
            if indexes.len() < 2 {
                continue;
            }
            if preserve_unresolved_protected
                && indexes.iter().any(|index| self.items[*index].keep_local)
            {
                // Before attachment references are materialized we cannot
                // compare content; never let a protected original lose the
                // group to a plain duplicate.
                continue;
            }
            // Two different user-linked originals are both irreplaceable; keep
            // both favorites unless they are byte-identical copies.
            let mut protected: Vec<(std::path::PathBuf, Option<Vec<u8>>)> = Vec::new();
            for index in indexes {
                let video = &self.items[*index];
                if video.keep_local
                    && usable_media(&video.path)
                    && !protected
                        .iter()
                        .any(|(path, _)| normalized(path) == normalized(&video.path))
                {
                    protected.push((video.path.clone(), media_digest(&video.path)));
                }
            }
            if protected.len() >= 2 {
                // Each protected copy may have its own UUID and learning data;
                // never collapse them, even when the bytes happen to match.
                continue;
            }
            let keeper = indexes
                .iter()
                .copied()
                .find(|index| {
                    let video = &self.items[*index];
                    video.keep_local && usable_media(&video.path)
                })
                .or_else(|| {
                    indexes
                        .iter()
                        .copied()
                        .find(|index| usable_media(&self.items[*index].path))
                })
                .unwrap_or(indexes[0]);
            for index in indexes {
                if *index != keeper {
                    merges.push((*index, keeper));
                }
            }
        }
        merges
    }

    fn merge_source_duplicates(
        &mut self,
        lib: Option<&Library>,
        preserve_unresolved_protected: bool,
    ) -> Result<(BTreeMap<String, String>, BTreeMap<PathBuf, PathBuf>)> {
        let merges = self.source_duplicate_merges(preserve_unresolved_protected);
        if merges.is_empty() {
            return Ok(Default::default());
        }
        let mut progress = lib.map(video_progress::Progress::load);
        let mut progress_changed = false;
        let mut id_map = BTreeMap::new();
        let mut path_map = BTreeMap::new();
        for (removed, keeper) in merges {
            let removed_video = self.items[removed].clone();
            let keeper_video = &mut self.items[keeper];
            let old_keeper_path = keeper_video.path.clone();
            keeper_video.keep_local |= removed_video.keep_local;
            if let Some(removed_origin) = &removed_video.origin
                && removed_origin.requires_credentials
                && let Some(origin) = keeper_video.origin.as_mut()
            {
                origin.requires_credentials = true;
            }
            if keeper_video.group.is_empty() && !removed_video.group.is_empty() {
                keeper_video.group = removed_video.group.clone();
            }
            let keeper_protected = keeper_video.keep_local && usable_media(&keeper_video.path);
            let removed_protected = removed_video.keep_local && usable_media(&removed_video.path);
            if removed_protected && !keeper_protected {
                keeper_video.path = removed_video.path.clone();
                keeper_video.keep_local = true;
            } else if !usable_media(&keeper_video.path) && usable_media(&removed_video.path) {
                keeper_video.path = removed_video.path.clone();
            }
            if let Some(progress) = progress.as_mut() {
                progress_changed |= progress.remap_video_id(&removed_video.id, &keeper_video.id);
                progress_changed |= progress.remap_path(&removed_video.path, &keeper_video.path);
                if old_keeper_path != keeper_video.path {
                    progress_changed |= progress.remap_path(&old_keeper_path, &keeper_video.path);
                }
            }
            if let Some(lib) = lib {
                if old_keeper_path != keeper_video.path {
                    let _ = crate::clip_marks::relocate_video_source(
                        lib,
                        &old_keeper_path,
                        &keeper_video.path,
                    );
                }
                if removed_video.path != keeper_video.path {
                    let _ = crate::clip_marks::relocate_video_source(
                        lib,
                        &removed_video.path,
                        &keeper_video.path,
                    );
                }
            }
            let keeper_path = keeper_video.path.clone();
            if removed_video.path != keeper_path {
                path_map.insert(removed_video.path.clone(), keeper_path.clone());
            }
            if old_keeper_path != keeper_path {
                path_map.insert(old_keeper_path, keeper_path);
            }
            id_map.insert(removed_video.id, keeper_video.id.clone());
        }
        if progress_changed && let (Some(progress), Some(lib)) = (&progress, lib) {
            progress.save(lib)?;
        }
        if let Some(selected) = self.selected.clone()
            && let Some(mapped) = id_map.get(&selected)
        {
            self.selected = Some(mapped.clone());
        }
        let removed: BTreeSet<String> = id_map.keys().cloned().collect();
        self.items.retain(|video| !removed.contains(&video.id));
        Ok((id_map, path_map))
    }

    /// Collapse legacy per-part bookmarks, preserving the selected part and every cache path.
    fn group_parts(&mut self) {
        let sources: Vec<_> = self.items.iter().filter_map(|v| v.series.clone()).collect();
        for video in &mut self.items {
            if video.series.is_none() {
                video.series = sources
                    .iter()
                    .find(|s| {
                        s.parts.iter().any(|p| {
                            p.path
                                .as_ref()
                                .is_some_and(|p| normalized(p) == normalized(&video.path))
                        })
                    })
                    .cloned();
            }
        }
        let mut grouped: Vec<Video> = Vec::new();
        for mut video in std::mem::take(&mut self.items) {
            if let Some(series) = &video.series {
                video.title = title(&video.path, Some(series));
                if let Some(existing) = grouped
                    .iter_mut()
                    .find(|v| v.series.as_ref().is_some_and(|old| old.base == series.base))
                {
                    if existing.keep_local
                        && video.keep_local
                        && let Some(existing_series) = &existing.series
                        && protected_series_conflict(existing_series, series)
                    {
                        video.sync_part();
                        grouped.push(video);
                        continue;
                    }
                    if existing.group.is_empty() {
                        existing.group = video.group.clone();
                    }
                    let selected = self.selected.as_ref() == Some(&video.id);
                    if let Some(existing_series) = existing.series.as_mut() {
                        merge_series(existing_series, series);
                    }
                    if selected {
                        existing.path = video.path;
                        self.selected = Some(existing.id.clone());
                    }
                    existing.title = title(&existing.path, existing.series.as_ref());
                    existing.sync_part();
                    continue;
                }
            }
            video.sync_part();
            grouped.push(video);
        }
        self.items = grouped;
    }
    /// Apply background metadata only to an existing source; never recreate removed favorites.
    pub fn update_title(&mut self, base: &str, title: &str) -> Result<bool> {
        let title = title.trim();
        ensure!(!title.is_empty(), "视频标题为空");
        let mut updated = false;
        for video in &mut self.items {
            if let Some(series) = video.series.as_mut().filter(|s| s.base == base) {
                series.title = title.to_owned();
                video.title = title.to_owned();
                updated = true;
            }
        }
        Ok(updated)
    }
    /// Merge a completed background download without selecting a source or changing its current P.
    pub fn cache_part(&mut self, key: &str, index: usize, path: &Path) -> Result<Option<String>> {
        let Some(video) = self.items.iter_mut().find(|v| v.id == key) else {
            return Ok(None);
        };
        ensure!(
            path.is_absolute() && path.is_file() && std::fs::metadata(path)?.len() > 0,
            "后台下载文件不存在或为空"
        );
        let series = video.series.as_mut().context("后台选集信息已改变")?;
        series.parts.get_mut(index).context("后台分P已不存在")?.path = Some(path.to_path_buf());
        Ok(Some(series.base.clone()))
    }
    pub fn cache_series_part(
        &mut self,
        incoming: &bilibili::Series,
        index: usize,
        path: &Path,
    ) -> Result<bool> {
        let selected = self.selected.clone();
        let position = self
            .items
            .iter()
            .position(|video| {
                Some(video.id.as_str()) == selected.as_deref()
                    && video
                        .series
                        .as_ref()
                        .is_some_and(|series| series.base == incoming.base)
            })
            .or_else(|| {
                self.items.iter().position(|video| {
                    video
                        .series
                        .as_ref()
                        .is_some_and(|series| series.base == incoming.base)
                })
            });
        let Some(position) = position else {
            return Ok(false);
        };
        let video = &mut self.items[position];
        ensure!(
            path.is_absolute() && path.is_file() && std::fs::metadata(path)?.len() > 0,
            "后台下载文件不存在或为空"
        );
        let series = video.series.as_mut().context("后台选集信息已改变")?;
        let mut part = incoming
            .parts
            .get(index)
            .context("后台分P已不存在")?
            .clone();
        part.path = Some(path.to_path_buf());
        let cached = series.cached(index).is_some();
        if let Some(existing) = series.parts.get_mut(index) {
            // Keep the path used by the saved playback position if this P already plays locally.
            if !cached {
                existing.path = part.path;
            }
        } else {
            series.parts.extend(
                incoming.parts[series.parts.len()..index]
                    .iter()
                    .cloned()
                    .map(|mut p| {
                        p.path = None;
                        p
                    }),
            );
            series.parts.push(part);
        }
        Ok(true)
    }
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1 && self.items.len() <= 10000,
            "视频收藏版本或条目数量无效"
        );
        ensure!(self.groups.len() <= 1000, "视频分组数量无效");
        let mut groups = BTreeSet::new();
        for group in &self.groups {
            ensure!(
                valid_group(group) && groups.insert(group.to_lowercase()),
                "视频分组名称无效或重复"
            );
        }
        let mut ids = BTreeSet::new();
        let mut paths = BTreeSet::new();
        for v in &self.items {
            ensure!(!v.id.is_empty(), "视频收藏包含空标识");
            ensure!(
                v.path.is_absolute(),
                "视频收藏包含非绝对路径：{}",
                v.path.display()
            );
            ensure!(!v.title.trim().is_empty(), "视频收藏包含空标题");
            ensure!(ids.insert(&v.id), "视频收藏包含重复标识");
            ensure!(paths.insert(&v.path), "视频收藏包含重复路径");
            ensure!(
                v.group.trim() == v.group
                    && v.group.chars().count() <= 40
                    && (v.group.is_empty() || groups.contains(&v.group.to_lowercase())),
                "收藏引用了无效的视频分组"
            );
            if let Some(s) = &v.series {
                ensure!(
                    !s.parts.is_empty()
                        && s.parts.len() <= 10000
                        && s.requested < s.parts.len()
                        && s.current.is_none_or(|i| i < s.parts.len())
                        && s.parts
                            .iter()
                            .enumerate()
                            .all(|(i, p)| p.number as usize == i + 1),
                    "收藏中的分P信息无效"
                );
                ensure!(
                    crate::process::normalize_bilibili(&s.base)? == s.base,
                    "收藏中的视频来源无效"
                );
            }
            if let Some(origin) = &v.origin {
                origin.validate()?;
            }
        }
        ensure!(
            self.selected.as_ref().is_none_or(|id| ids.contains(id)),
            "收藏中的当前选择不存在"
        );
        Ok(())
    }
    pub fn save(&self, lib: &Library) -> Result<()> {
        let mut db = lib.db()?;
        let tx = db.transaction()?;
        self.save_in(&tx)?;
        tx.commit()?;
        Ok(())
    }

    // The caller saves both settings in the same transaction, including during restore and sync.
    pub(crate) fn save_in(&self, db: &rusqlite::Connection) -> Result<()> {
        self.validate()?;
        let mut favorites = self.clone();
        let groups = Groups {
            names: std::mem::take(&mut favorites.groups),
            assignments: favorites
                .items
                .iter_mut()
                .filter(|video| !video.group.is_empty())
                .map(|video| (video.id.clone(), std::mem::take(&mut video.group)))
                .collect(),
        };
        for (key, value) in [
            (FAVORITES_KEY, serde_json::to_string(&favorites)?),
            (GROUPS_KEY, serde_json::to_string(&groups)?),
        ] {
            db.execute(
                "INSERT INTO app_settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE value<>excluded.value",
                rusqlite::params![key, value],
            )?;
        }
        crate::video_model::sync_in(db, self)?;
        Ok(())
    }
    /// Validate the whole import before changing the collection; preserve input ordering.
    pub fn add(
        &mut self,
        paths: &[PathBuf],
        series: Option<&bilibili::Series>,
    ) -> Result<Vec<String>> {
        self.add_in_group(paths, series, "")
    }
    /// Import new videos into one group; existing favorites keep their current group.
    pub fn add_in_group(
        &mut self,
        paths: &[PathBuf],
        series: Option<&bilibili::Series>,
        group: &str,
    ) -> Result<Vec<String>> {
        self.add_in_group_with_origin(paths, series, group, None)
    }
    /// Import with a known online source. Bilibili sources are derived from the
    /// series/part; external sources must be supplied by the downloader.
    pub fn add_in_group_with_origin(
        &mut self,
        paths: &[PathBuf],
        series: Option<&bilibili::Series>,
        group: &str,
        origin: Option<&video_source::Origin>,
    ) -> Result<Vec<String>> {
        self.add_in_group_with_origin_mode(paths, series, group, origin, false)
    }

    /// Select/open a specific part: unlike an import, this must make the
    /// requested path current even when another part of the favorite was.
    pub fn activate_in_group_with_origin(
        &mut self,
        paths: &[PathBuf],
        series: Option<&bilibili::Series>,
        group: &str,
        origin: Option<&video_source::Origin>,
    ) -> Result<Vec<String>> {
        self.add_in_group_with_origin_mode(paths, series, group, origin, true)
    }

    fn add_in_group_with_origin_mode(
        &mut self,
        paths: &[PathBuf],
        series: Option<&bilibili::Series>,
        group: &str,
        origin: Option<&video_source::Origin>,
        activate_part: bool,
    ) -> Result<Vec<String>> {
        let group = if group == UNGROUPED { "" } else { group.trim() };
        ensure!(
            group.is_empty() || (group != UNGROUPED && group.chars().count() <= 40),
            "视频分组名称无效"
        );
        ensure!(!paths.is_empty(), "请选择视频文件");
        for path in paths {
            ensure!(
                path.is_file() && std::fs::metadata(path)?.len() > 0,
                "视频文件不存在或为空：{}",
                path.display()
            );
        }
        let mut next = self.clone();
        if !group.is_empty() && !next.groups.iter().any(|name| name == group) {
            next.groups.push(group.to_owned());
        }
        let mut added = Vec::new();
        for input in paths {
            let path = normalized(input);
            ensure!(path.is_absolute(), "视频路径无效");
            let associated = series
                .filter(|s| {
                    s.parts.iter().any(|p| {
                        p.path
                            .as_ref()
                            .is_some_and(|p| normalized(p) == normalized(&path))
                    })
                })
                .cloned();
            let derived_origin = associated.as_ref().and_then(|series| {
                series
                    .parts
                    .iter()
                    .position(|part| {
                        part.path
                            .as_ref()
                            .is_some_and(|part| normalized(part) == normalized(&path))
                    })
                    .and_then(|index| {
                        video_source::Origin::from_bilibili_series(series, index).ok()
                    })
            });
            let origin = origin.cloned().or(derived_origin);
            let same_origin = origin.as_ref().is_some_and(|origin| {
                next.items.iter().any(|v| {
                    v.origin
                        .as_ref()
                        .is_some_and(|old| old.source_key() == origin.source_key())
                })
            });
            if let Some(existing) = next.items.iter_mut().find(|v| {
                normalized(&v.path) == path
                    || associated
                        .as_ref()
                        .is_some_and(|s| v.series.as_ref().is_some_and(|old| old.base == s.base))
                    || (same_origin
                        && origin.as_ref().is_some_and(|origin| {
                            v.origin
                                .as_ref()
                                .is_some_and(|old| old.source_key() == origin.source_key())
                        }))
            }) {
                let same_series_base = associated.as_ref().is_some_and(|incoming| {
                    existing
                        .series
                        .as_ref()
                        .is_some_and(|old| old.base == incoming.base)
                });
                let preserve_current =
                    !activate_part && same_series_base && existing.path.is_file();
                if let Some(series) = associated {
                    if let Some(old) = &mut existing.series {
                        merge_series(old, &series);
                    } else {
                        existing.series = Some(series);
                    }
                    existing.title = title(&path, existing.series.as_ref());
                }
                let part_switch = activate_part && same_series_base;
                if normalized(&existing.path) != path
                    && !preserve_current
                    && (part_switch || !(existing.keep_local && usable_media(&existing.path)))
                {
                    existing.path = path.clone();
                }
                let protected_kept = normalized(&existing.path) != path
                    && existing.keep_local
                    && !part_switch
                    && !preserve_current;
                if let Some(mut origin) = origin {
                    if protected_kept {
                        // Keep the user-protected local file and do not forge a
                        // download sidecar for the newly opened source.
                        if !added.contains(&existing.id) {
                            added.push(existing.id.clone());
                        }
                        continue;
                    }
                    if preserve_current {
                        // Keep the previous favorite path, but select the part
                        // the user actually opened and record its evidence.
                        if let Some(series) = &mut existing.series
                            && let Some(index) = series.parts.iter().position(|part| {
                                part.path
                                    .as_ref()
                                    .is_some_and(|part| normalized(part) == path)
                            })
                        {
                            series.current = Some(index);
                        }
                        if !added.contains(&existing.id) {
                            added.push(existing.id.clone());
                        }
                        continue;
                    }
                    if existing
                        .origin
                        .as_ref()
                        .is_some_and(|old| old.requires_credentials)
                        && existing
                            .origin
                            .as_ref()
                            .is_some_and(|old| old.source_key() == origin.source_key())
                    {
                        origin.requires_credentials = true;
                    }
                    existing.origin = Some(origin);
                }
                existing.sync_part();
                if !added.contains(&existing.id) {
                    added.push(existing.id.clone());
                }
                continue;
            }
            let key = id();
            next.items.push(Video {
                id: key.clone(),
                title: title(&path, associated.as_ref()),
                path,
                series: associated,
                origin,
                keep_local: false,
                group: group.to_owned(),
            });
            added.push(key);
        }
        // Also absorb legacy local records that now have a known source.
        let old_ids: Vec<_> = added
            .iter()
            .filter_map(|id| {
                next.items
                    .iter()
                    .find(|v| &v.id == id)
                    .map(|video| (id.clone(), video.path.clone()))
            })
            .collect();
        next.group_parts();
        added = old_ids
            .iter()
            .filter_map(|(_, path)| {
                next.items
                    .iter()
                    .find(|v| v.contains(path))
                    .map(|v| v.id.clone())
            })
            .collect();
        added.dedup();
        for (_, path) in old_ids {
            if let Some(video) = next.items.iter_mut().find(|v| v.contains(&path)) {
                video.path = path;
                video.sync_part();
            }
        }
        if activate_part
            && let Some((id, path)) = added.iter().find_map(|id| {
                next.items
                    .iter()
                    .find(|v| &v.id == id)
                    .map(|v| (id.clone(), v.path.clone()))
            })
            && let Some(video) = next.items.iter_mut().find(|v| v.id == id)
            && video.contains(&path)
        {
            video.path = path;
            video.sync_part();
        }
        next.sync_groups();
        next.validate()?;
        *self = next;
        Ok(added)
    }
    pub fn has_group(&self, group: &str) -> bool {
        !group.is_empty()
            && group != UNGROUPED
            && (self.groups.iter().any(|name| name == group)
                || self.items.iter().any(|video| video.group == group))
    }
    fn has_group_ci(&self, group: &str) -> bool {
        self.groups
            .iter()
            .any(|name| name.eq_ignore_ascii_case(group))
            || self
                .items
                .iter()
                .any(|video| video.group.eq_ignore_ascii_case(group))
    }
    pub fn group_count(&self, group: &str) -> usize {
        self.items
            .iter()
            .filter(|video| matches_group(video, group))
            .count()
    }
    pub fn create_group(&mut self, name: &str) -> Result<String> {
        let name = group_name(name)?;
        ensure!(!self.has_group_ci(&name), "视频分组已存在");
        self.groups.push(name.clone());
        Ok(name)
    }
    pub fn rename_group(&mut self, old: &str, name: &str) -> Result<String> {
        ensure!(self.has_group(old), "视频分组不存在");
        let name = group_name(name)?;
        ensure!(
            name.eq_ignore_ascii_case(old) || !self.has_group_ci(&name),
            "视频分组已存在"
        );
        if let Some(group) = self.groups.iter_mut().find(|group| *group == old) {
            *group = name.clone();
        } else {
            self.groups.push(name.clone());
        }
        for video in &mut self.items {
            if video.group == old {
                video.group = name.clone();
            }
        }
        Ok(name)
    }
    pub fn remove_group(&mut self, group: &str) -> Result<usize> {
        ensure!(self.has_group(group), "视频分组不存在");
        self.groups.retain(|name| name != group);
        let mut moved = 0;
        for video in &mut self.items {
            if video.group == group {
                video.group.clear();
                moved += 1;
            }
        }
        Ok(moved)
    }
    pub fn set_group(&mut self, key: &str, group: &str) -> Result<()> {
        let group = if group == UNGROUPED { "" } else { group.trim() };
        ensure!(group.is_empty() || self.has_group(group), "视频分组不存在");
        if !group.is_empty() && !self.groups.iter().any(|name| name == group) {
            self.groups.push(group.to_owned());
        }
        let video = self
            .items
            .iter_mut()
            .find(|video| video.id == key)
            .context("该视频已移出收藏")?;
        video.group = group.to_owned();
        Ok(())
    }
    /// Fill missing group names from videos and normalize duplicate spellings.
    pub(crate) fn sync_groups(&mut self) {
        let mut groups = Vec::new();
        let mut canonical = BTreeMap::new();
        for group in std::mem::take(&mut self.groups) {
            let group = group.trim().to_owned();
            if group.is_empty() || group == UNGROUPED {
                continue;
            }
            let key = group.to_lowercase();
            if let std::collections::btree_map::Entry::Vacant(entry) = canonical.entry(key) {
                entry.insert(group.clone());
                groups.push(group);
            }
        }
        for video in &mut self.items {
            video.group = video.group.trim().to_owned();
            if video.group == UNGROUPED {
                video.group.clear();
            }
            if video.group.is_empty() {
                continue;
            }
            let key = video.group.to_lowercase();
            if let Some(existing) = canonical.get(&key) {
                video.group = existing.clone();
            } else {
                canonical.insert(key, video.group.clone());
                groups.push(video.group.clone());
            }
        }
        self.groups = groups;
    }
    pub fn select(&mut self, key: &str) -> Result<Video> {
        let video = self
            .items
            .iter_mut()
            .find(|v| v.id == key)
            .context("该视频已移出收藏")?;
        let path = video
            .resume_path()
            .context("视频尚未下载完成、来源校验失败或文件已移动；请重新下载或导入")?;
        video.path = path;
        video.sync_part();
        ensure!(
            video.path.is_file() && std::fs::metadata(&video.path)?.len() > 0,
            "视频文件已移动或删除，请重新导入；可直接移除此收藏"
        );
        let video = video.clone();
        self.selected = Some(key.into());
        Ok(video)
    }
    pub fn active(&self) -> Option<&Video> {
        self.selected
            .as_ref()
            .and_then(|id| self.items.iter().find(|v| &v.id == id))
    }
    pub fn remove(&mut self, key: &str) -> Result<Video> {
        let index = self
            .items
            .iter()
            .position(|v| v.id == key)
            .context("该视频已移出收藏")?;
        let video = self.items.remove(index);
        if self.selected.as_deref() == Some(key) {
            self.selected = None;
        }
        Ok(video)
    }
}
pub(crate) fn valid_group(name: &str) -> bool {
    name.trim() == name && !name.is_empty() && name.chars().count() <= 40 && name != UNGROUPED
}

fn group_name(name: &str) -> Result<String> {
    let name = name.trim();
    ensure!(!name.is_empty(), "请输入视频分组名称");
    ensure!(name.chars().count() <= 40, "视频分组名称不能超过 40 个字符");
    ensure!(
        name != UNGROUPED && name != "全部" && name != "未分组",
        "视频分组名称无效"
    );
    Ok(name.to_owned())
}
pub fn matches_group(video: &Video, filter: &str) -> bool {
    if filter.is_empty() {
        true
    } else if filter == UNGROUPED {
        video.group.is_empty()
    } else {
        video.group == filter
    }
}

/// Choose the next `(video_id, group)` for automatic video progression.
/// `loop_mode`: `0` = single-pass sequential, `3` = wrap within `current_group`,
/// `10` = wrap across all groups (`groups` + `UNGROUPED`).
#[allow(clippy::too_many_arguments)]
pub fn next_video_in_loop(
    items: &[Video],
    groups: &[String],
    current_group: &str,
    current_id: Option<&str>,
    current_path: &Path,
    loop_mode: usize,
    is_visible: impl Fn(&Video) -> bool,
    is_playable: impl Fn(&Video) -> bool,
) -> Option<(String, String)> {
    let group_items = |group: &str| -> Vec<&Video> {
        items
            .iter()
            .filter(|v| matches_group(v, group) && is_visible(v))
            .collect()
    };
    let visible = group_items(current_group);
    let current_index = current_id
        .and_then(|id| visible.iter().position(|video| video.id == id))
        .or_else(|| {
            visible
                .iter()
                .position(|video| crate::video_progress::same_media_path(&video.path, current_path))
        });
    if let Some(index) = current_index
        && let Some(video) = visible.iter().skip(index + 1).find(|v| is_playable(v))
    {
        return Some((video.id.clone(), current_group.to_string()));
    }
    match loop_mode {
        3 => visible
            .iter()
            .find(|v| is_playable(v))
            .map(|video| (video.id.clone(), current_group.to_string())),
        10 => {
            let mut order = groups.to_vec();
            if !order.iter().any(|g| g == UNGROUPED) {
                order.push(UNGROUPED.to_string());
            }
            if !order.iter().any(|g| g == current_group) {
                order.push(current_group.to_string());
            }
            let start = order.iter().position(|g| g == current_group).unwrap_or(0);
            for offset in 1..order.len() {
                let group = &order[(start + offset) % order.len()];
                if let Some(video) = group_items(group).into_iter().find(|v| is_playable(v)) {
                    return Some((video.id.clone(), group.clone()));
                }
            }
            visible
                .iter()
                .find(|v| is_playable(v))
                .map(|video| (video.id.clone(), current_group.to_string()))
        }
        _ => None,
    }
}

impl Collection {
    /// Resolve the concrete library file behind a stored source path.
    ///
    /// Checks the favorite's active file first, then every downloaded series
    /// part. A flashcard cut from P2 must reopen P2 even when P1 is the
    /// favorite's current file, so returning the matched part is intentional.
    pub fn resolve_media_path(&self, path: &Path) -> Option<PathBuf> {
        self.items.iter().find_map(|video| {
            if !video.path.as_os_str().is_empty() && media_path_matches(&video.path, path) {
                return Some(video.path.clone());
            }
            video.series.as_ref()?.parts.iter().find_map(|part| {
                part.path
                    .as_deref()
                    .filter(|part_path| media_path_matches(part_path, path))
                    .map(Path::to_path_buf)
            })
        })
    }

    /// Resolve a source path with a concrete MediaInstance fallback for stale
    /// paths, then map that location back to the favorite part that owns it.
    pub fn resolve_media_path_for(
        &self,
        lib: &Library,
        path: &Path,
        instance_id: Option<&str>,
    ) -> Option<PathBuf> {
        self.resolve_media_path(path).or_else(|| {
            let location = instance_location(lib, instance_id?)?;
            self.resolve_media_path(&location)
        })
    }
}
impl Video {
    /// Stable source for a particular part/path of this favorite.
    pub fn origin_for_path(&self, path: &Path) -> Option<video_source::Origin> {
        if let Some(series) = &self.series
            && let Some(index) = series.parts.iter().position(|part| {
                part.path
                    .as_ref()
                    .is_some_and(|part| normalized(part) == normalized(path))
            })
        {
            return video_source::Origin::from_bilibili_series(series, index).ok();
        }
        self.origin.clone()
    }
    pub fn current_origin(&self) -> Option<video_source::Origin> {
        self.origin_for_path(&self.path).or_else(|| {
            self.series
                .as_ref()
                .and_then(|series| {
                    let index = series.current.unwrap_or(series.requested);
                    video_source::Origin::from_bilibili_series(series, index).ok()
                })
                .or_else(|| self.origin.clone())
        })
    }
    /// A known source can always be retried by the user. `requires_credentials`
    /// only controls whether light backups must keep the local original; it
    /// must not hide "download and play" or block a browser-cookie retry.
    pub fn can_download(&self) -> bool {
        self.series.is_some() || self.origin.is_some()
    }
    pub fn contains(&self, path: &Path) -> bool {
        normalized(&self.path) == normalized(path)
            || self.series.as_ref().is_some_and(|s| {
                s.parts.iter().any(|p| {
                    p.path
                        .as_ref()
                        .is_some_and(|p| normalized(p) == normalized(path))
                })
            })
    }
    /// Path for reopening the favorite: its current part wins, then the
    /// favorite's own file, then any cached part for an incomplete download.
    pub fn resume_path(&self) -> Option<PathBuf> {
        let trusted = |path: &Path, origin: Option<&video_source::Origin>| {
            self.keep_local
                || origin.is_none_or(|origin| video_source::media_matches_origin(path, origin))
        };
        if let Some(series) = &self.series {
            let current = series.current.unwrap_or(series.requested);
            for index in std::iter::once(current).chain(0..series.parts.len()) {
                if index >= series.parts.len() {
                    continue;
                }
                let Some(path) = series.cached(index) else {
                    continue;
                };
                let origin = video_source::Origin::from_bilibili_series(series, index)
                    .ok()
                    .or_else(|| self.origin.clone());
                if trusted(&path, origin.as_ref()) {
                    return Some(path);
                }
            }
        }
        (self.path.is_file()
            && std::fs::metadata(&self.path).is_ok_and(|m| m.len() > 0)
            && trusted(&self.path, self.origin.as_ref()))
        .then(|| self.path.clone())
    }
    pub fn playable_path(&self) -> Option<PathBuf> {
        if self.path.is_file() && std::fs::metadata(&self.path).is_ok_and(|m| m.len() > 0) {
            return Some(self.path.clone());
        }
        self.series
            .as_ref()
            .and_then(|s| (0..s.parts.len()).find_map(|i| s.cached(i)))
    }
    fn sync_part(&mut self) {
        if let Some(s) = &mut self.series {
            s.current = s.parts.iter().position(|p| {
                p.path
                    .as_ref()
                    .is_some_and(|p| normalized(p) == normalized(&self.path))
            });
        }
    }
}
fn merge_series(old: &mut bilibili::Series, incoming: &bilibili::Series) {
    // Keep cached paths when metadata fetched again has no downloads yet.
    if incoming.parts.len() > old.parts.len() {
        let mut merged = incoming.clone();
        if merged.title.trim().is_empty() {
            merged.title = old.title.clone();
        }
        for (i, part) in old.parts.iter().enumerate() {
            if merged.parts[i].path.is_none() {
                merged.parts[i].path = part.path.clone();
            }
        }
        *old = merged;
    } else {
        if !incoming.title.trim().is_empty() {
            old.title = incoming.title.clone();
        }
        for (i, part) in incoming.parts.iter().enumerate() {
            if part.path.is_some() {
                old.parts[i].path = part.path.clone();
            }
        }
    }
}
fn title(path: &Path, series: Option<&bilibili::Series>) -> String {
    if let Some(s) = series {
        if !s.title.trim().is_empty() {
            return s.title.trim().to_owned();
        }
        // Offline migration: show a readable downloaded name while source metadata loads.
        let first = s
            .parts
            .iter()
            .find_map(|p| p.path.as_deref())
            .unwrap_or(path);
        let stem = first.file_stem().unwrap_or_default().to_string_lossy();
        let source = s.base.rsplit('/').next().unwrap_or_default();
        if let Some((name, suffix)) = stem.rsplit_once(" [")
            && suffix
                .strip_suffix(']')
                .is_some_and(|id| id == source || id.starts_with(&format!("{source}_p")))
            && !name.trim().is_empty()
        {
            return name.trim().to_owned();
        }
        if !stem.trim().is_empty() {
            return stem.into_owned();
        }
        return "bilibili 视频".into();
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    if let Some(source) = path
        .parent()
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        && let Some((name, suffix)) = stem.rsplit_once(" [")
        && suffix.strip_suffix(']').is_some_and(|id| match source {
            "remote-youtube" => {
                id.len() == 11
                    && id
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
            }
            "remote-douyin" | "remote-tiktok" => {
                (15..=25).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_digit())
            }
            "remote-x" | "remote-facebook" => {
                !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit())
            }
            "remote-instagram" => crate::process::valid_instagram_shortcode(id),
            "remote-weibo" => {
                !id.is_empty()
                    && id
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            }
            _ => false,
        })
        && !name.trim().is_empty()
    {
        return name.trim().to_owned();
    }
    stem.into_owned()
}

#[cfg(test)]
mod loop_tests {
    use super::*;

    fn video(id: &str, group: &str) -> Video {
        Video {
            id: id.into(),
            title: id.into(),
            path: PathBuf::from(format!("/tmp/{id}.mp4")),
            series: None,
            origin: None,
            keep_local: false,
            group: group.into(),
        }
    }

    #[test]
    fn video_group_and_across_group_loop_selection() {
        let items = vec![
            video("a1", "A"),
            video("a2", "A"),
            video("b1", "B"),
            video("u1", ""),
        ];
        let groups = vec!["A".into(), "Empty".into(), "B".into()];
        let all = |_: &Video| true;

        // Sequential stops at end of group A.
        assert_eq!(
            next_video_in_loop(
                &items,
                &groups,
                "A",
                Some("a2"),
                Path::new("/tmp/a2.mp4"),
                0,
                all,
                all
            ),
            None
        );
        // Group loop wraps from a2 back to a1.
        assert_eq!(
            next_video_in_loop(
                &items,
                &groups,
                "A",
                Some("a2"),
                Path::new("/tmp/a2.mp4"),
                3,
                all,
                all
            ),
            Some(("a1".into(), "A".into()))
        );
        // Across-groups skips Empty and moves from a2 to b1.
        assert_eq!(
            next_video_in_loop(
                &items,
                &groups,
                "A",
                Some("a2"),
                Path::new("/tmp/a2.mp4"),
                10,
                all,
                all
            ),
            Some(("b1".into(), "B".into()))
        );
        // Across-groups moves from B to UNGROUPED (u1), then wraps back to A (a1).
        assert_eq!(
            next_video_in_loop(
                &items,
                &groups,
                "B",
                Some("b1"),
                Path::new("/tmp/b1.mp4"),
                10,
                all,
                all
            ),
            Some(("u1".into(), UNGROUPED.into()))
        );
        assert_eq!(
            next_video_in_loop(
                &items,
                &groups,
                UNGROUPED,
                Some("u1"),
                Path::new("/tmp/u1.mp4"),
                10,
                all,
                all
            ),
            Some(("a1".into(), "A".into()))
        );
        // Respects star_only filter: only a2 and u1 are visible.
        let starred = |v: &Video| matches!(v.id.as_str(), "a2" | "u1");
        assert_eq!(
            next_video_in_loop(
                &items,
                &groups,
                "A",
                Some("a2"),
                Path::new("/tmp/a2.mp4"),
                10,
                starred,
                all
            ),
            Some(("u1".into(), UNGROUPED.into()))
        );
        // Single playable video in group loops back to itself.
        assert_eq!(
            next_video_in_loop(
                &items,
                &groups,
                "A",
                Some("a2"),
                Path::new("/tmp/a2.mp4"),
                3,
                starred,
                all
            ),
            Some(("a2".into(), "A".into()))
        );
    }
}
