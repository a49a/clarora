//! V4 Phase B: stable origin/part/instance identity.
//!
//! The legacy `video_favorites_v1` JSON remains the UI projection until B4, but
//! migration materializes the typed graph here so subtitles, tasks and sync can
//! bind to an instance UUID instead of a path or `Series.base`.
use crate::{
    bilibili,
    data::Library,
    video_library::{Collection, Video},
    video_source::{Origin, Platform},
};
use anyhow::{Context, Result, ensure};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fmt, fs,
    path::{Path, PathBuf},
    str::FromStr,
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

/// Namespace for legacy library/favorite identifiers that were not UUIDs.
pub const NS_LEGACY_FAVORITE: Uuid = Uuid::from_u128(0x2f6d5a3c_9e8b_4a7d_8f10_51c7e2a9b604);
/// Namespace for deterministic legacy instance UUIDv5 values.
pub const NS_LEGACY_INSTANCE: Uuid = Uuid::from_u128(0x7a1c4e90_2b3d_4f56_a8c9_0d1e2f3a4b5c);
pub const MIGRATION_KEY: &str = "video_model_v1";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(try_from = "String", into = "String")]
pub enum PartKey {
    Single,
    BilibiliPart(u32),
    MediaIndex(u32),
}
impl PartKey {
    pub fn parse(value: &str) -> Result<Self> {
        if value == "single" {
            return Ok(Self::Single);
        }
        if let Some(n) = value.strip_prefix('p') {
            let n = n.parse::<u32>().context("分P序号无效")?;
            ensure!(n > 0, "分P序号必须从1开始");
            return Ok(Self::BilibiliPart(n));
        }
        if let Some(n) = value.strip_prefix('m') {
            let n = n.parse::<u32>().context("媒体序号无效")?;
            ensure!(n > 0, "媒体序号必须从1开始");
            return Ok(Self::MediaIndex(n));
        }
        anyhow::bail!("未知分P键：{value}")
    }
    pub fn as_str(&self) -> String {
        match self {
            Self::Single => "single".into(),
            Self::BilibiliPart(n) => format!("p{n}"),
            Self::MediaIndex(n) => format!("m{n}"),
        }
    }
}
impl fmt::Display for PartKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_str())
    }
}
impl FromStr for PartKey {
    type Err = anyhow::Error;
    fn from_str(value: &str) -> Result<Self> {
        Self::parse(value)
    }
}
impl TryFrom<String> for PartKey {
    type Error = anyhow::Error;
    fn try_from(value: String) -> Result<Self> {
        Self::parse(&value)
    }
}
impl From<PartKey> for String {
    fn from(value: PartKey) -> Self {
        value.as_str()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct OriginKey {
    pub platform: String,
    pub work_id: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct OriginPart {
    pub origin: OriginKey,
    pub part: PartKey,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MediaInstance {
    pub instance_id: String,
    pub origin_part: Option<OriginPart>,
    pub expected_sha256: Option<String>,
    pub expected_length: Option<u64>,
    pub retention: String,
    pub provenance: String,
    pub attachment_id: Option<String>,
    pub locator_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FavoritePart {
    pub favorite_id: String,
    pub part: PartKey,
    pub instance_id: String,
    pub label: String,
    pub order: u32,
    pub binding_revision: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DeviceState {
    pub device_id: String,
    pub active_favorite_id: Option<String>,
    pub active_part: Option<PartKey>,
    pub active_instance_id: Option<String>,
    pub player_revision: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MigrationReport {
    pub favorites: usize,
    pub instances: usize,
    pub bindings: usize,
    pub unresolved: usize,
    pub already_migrated: bool,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
fn legacy_revision() -> String {
    "0:0:legacy:0".into()
}

pub fn favorite_uuid(legacy_id: &str) -> String {
    if let Ok(uuid) = Uuid::parse_str(legacy_id) {
        return uuid.to_string();
    }
    Uuid::new_v5(&NS_LEGACY_FAVORITE, legacy_id.as_bytes()).to_string()
}

fn digest_file(path: &Path) -> Option<(String, u64)> {
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    if length == 0 {
        return None;
    }
    let mut digest = Sha256::new();
    std::io::copy(&mut file, &mut digest).ok()?;
    Some((hex::encode(digest.finalize()), length))
}

fn origin_platform(platform: Platform) -> String {
    platform.as_str().into()
}

fn part_for(origin: Option<&Origin>, series: Option<&bilibili::Series>, index: usize) -> PartKey {
    if series.is_some() {
        let number = series
            .and_then(|series| series.parts.get(index))
            .map(|part| part.number)
            .unwrap_or_else(|| (index + 1) as u32);
        return PartKey::BilibiliPart(number);
    }
    match origin {
        Some(origin) if origin.platform == Platform::Bilibili => {
            let number = origin
                .part
                .as_deref()
                .and_then(|part| part.parse::<u32>().ok())
                .unwrap_or(1);
            PartKey::BilibiliPart(number)
        }
        Some(origin) if origin.platform == Platform::X => origin
            .part
            .as_deref()
            .and_then(|part| part.parse::<u32>().ok())
            .map(PartKey::MediaIndex)
            .unwrap_or(PartKey::Single),
        _ => PartKey::Single,
    }
}

fn stable_instance_id(favorite_id: &str, part: &PartKey, discriminator: &str) -> String {
    Uuid::new_v5(
        &NS_LEGACY_INSTANCE,
        format!("{favorite_id}\0{part}\0{discriminator}").as_bytes(),
    )
    .to_string()
}

fn insert_origin(tx: &rusqlite::Connection, origin: &OriginKey) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO video_origins(platform, work_id) VALUES(?,?)",
        params![origin.platform, origin.work_id],
    )?;
    Ok(())
}

fn insert_part(
    tx: &rusqlite::Connection,
    origin: &OriginKey,
    part: &PartKey,
    title: &str,
    order: u32,
) -> Result<()> {
    insert_origin(tx, origin)?;
    tx.execute(
        "INSERT OR IGNORE INTO video_parts(platform, work_id, part_key, title, ord) VALUES(?,?,?,?,?)",
        params![origin.platform, origin.work_id, part.as_str(), title, order],
    )?;
    Ok(())
}

fn insert_instance(tx: &rusqlite::Connection, instance: &MediaInstance) -> Result<()> {
    let (platform, work_id, part_key) = match &instance.origin_part {
        Some(origin_part) => (
            Some(origin_part.origin.platform.clone()),
            Some(origin_part.origin.work_id.clone()),
            Some(origin_part.part.as_str()),
        ),
        None => (None, None, None),
    };
    tx.execute(
        "INSERT OR IGNORE INTO video_instances(instance_id, platform, work_id, part_key, expected_sha256, expected_length, retention, provenance, attachment_id, locator_id, created_ms) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
        params![
            instance.instance_id,
            platform,
            work_id,
            part_key,
            instance.expected_sha256,
            instance.expected_length,
            instance.retention,
            instance.provenance,
            instance.attachment_id,
            instance.locator_id,
            now_ms(),
        ],
    )?;
    Ok(())
}

fn source_of(video: &Video) -> (Option<OriginKey>, Option<OriginPartCount>) {
    let origin = video.origin.clone().or_else(|| {
        video.series.as_ref().and_then(|series| {
            let index = series
                .parts
                .iter()
                .position(|part| part.path.as_ref() == Some(&video.path))
                .or(series.current)
                .unwrap_or(series.requested);
            Origin::from_bilibili_series(series, index).ok()
        })
    });
    let origin_key = origin.as_ref().map(|origin| OriginKey {
        platform: origin_platform(origin.platform),
        work_id: origin.id.clone(),
    });
    (origin_key, None)
}

#[derive(Clone, Copy, Debug)]
struct OriginPartCount;

/// Materialize one legacy `Video` plus all cached series parts into typed rows.
#[allow(clippy::too_many_arguments)]
fn migrate_video(
    tx: &rusqlite::Connection,
    video: &Video,
    selected: bool,
    counts: &mut MigrationReport,
) -> Result<()> {
    let favorite_id = favorite_uuid(&video.id);
    let (origin_key, _) = source_of(video);
    let created_ms = now_ms();
    if let Some(origin) = &origin_key {
        insert_origin(tx, origin)?;
    }
    tx.execute(
        "INSERT OR IGNORE INTO video_favorites(favorite_id, legacy_id, origin_json, series_json, platform, work_id, merge_class, title, created_revision, created_ms) VALUES(?,?,?,?,?,?,?,?,?,?)",
        params![
            favorite_id,
            video.id,
            video.origin.as_ref().map(serde_json::to_string).transpose()?,
            video.series.as_ref().map(serde_json::to_string).transpose()?,
            origin_key.as_ref().map(|o| o.platform.clone()),
            origin_key.as_ref().map(|o| o.work_id.clone()),
            "auto",
            video.title,
            legacy_revision(),
            created_ms,
        ],
    )?;
    counts.favorites += 1;
    if !video.group.is_empty() {
        tx.execute(
            "INSERT OR IGNORE INTO video_favorite_groups(favorite_id, group_name) VALUES(?,?)",
            params![favorite_id, video.group],
        )?;
    }
    let mut bind_part = |part: PartKey, path: &Path, title: &str, order: u32| -> Result<String> {
        match &part {
            PartKey::BilibiliPart(n) | PartKey::MediaIndex(n) if *n == 0 => {
                anyhow::bail!("分P序号为0");
            }
            _ => {}
        }
        let digest = digest_file(path);
        let (sha256, length) = match &digest {
            Some((sha, len)) => (Some(sha.clone()), Some(*len)),
            None => (None, None),
        };
        let origin_part = origin_key.as_ref().map(|origin| OriginPart {
            origin: origin.clone(),
            part: part.clone(),
        });
        let discriminator = sha256
            .clone()
            .or_else(|| {
                origin_part.as_ref().map(|o| {
                    format!(
                        "origin:{}:{}:{}",
                        o.origin.platform, o.origin.work_id, o.part
                    )
                })
            })
            .unwrap_or_else(|| {
                let meta = std::fs::metadata(path).ok();
                format!(
                    "slot:{}:{}:{}",
                    path.to_string_lossy(),
                    meta.as_ref().map_or(0, std::fs::Metadata::len),
                    meta.and_then(|m| m.modified().ok())
                        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_millis())
                )
            });
        let instance_id = stable_instance_id(&favorite_id, &part, &discriminator);
        if let Some(origin) = &origin_key {
            insert_part(tx, origin, &part, title, order)?;
        }
        let verified = crate::video_source::Origin::read_sidecar(path).is_some();
        insert_instance(
            tx,
            &MediaInstance {
                instance_id: instance_id.clone(),
                origin_part,
                expected_sha256: sha256,
                expected_length: length,
                retention: if video.keep_local {
                    "protected".into()
                } else {
                    "redownloadable".into()
                },
                provenance: if verified {
                    "verified_legacy_download".into()
                } else {
                    "user_association".into()
                },
                attachment_id: digest.as_ref().map(|(sha, _)| sha.clone()),
                locator_id: None,
            },
        )?;
        counts.instances += 1;
        tx.execute(
            "INSERT OR IGNORE INTO video_favorite_parts(favorite_id, part_key, instance_id, label, ord, binding_revision) VALUES(?,?,?,?,?,?)",
            params![favorite_id, part.as_str(), instance_id, title, order, legacy_revision()],
        )?;
        let location_path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let location_id = Uuid::new_v5(
            &NS_LEGACY_INSTANCE,
            format!(
                "location\0{instance_id}\0{}",
                location_path.to_string_lossy()
            )
            .as_bytes(),
        )
        .to_string();
        tx.execute(
            "INSERT OR IGNORE INTO video_locations(location_id, instance_id, device_path, file_sha256, length, available, verified, updated_ms) VALUES(?,?,?,?,?,?,?,?)",
            params![
                location_id,
                instance_id,
                location_path.to_string_lossy(),
                digest.as_ref().map(|(sha, _)| sha.clone()),
                length,
                u8::from(path.is_file()),
                u8::from(verified),
                now_ms(),
            ],
        )?;
        counts.bindings += 1;
        Ok(instance_id)
    };
    let mut active_instance = None;
    if let Some(series) = &video.series {
        for (index, part) in series.parts.iter().enumerate() {
            let Some(path) = &part.path else { continue };
            let part_key = PartKey::BilibiliPart(part.number);
            let instance = bind_part(part_key.clone(), path, &part.title, index as u32)?;
            let current = series.current.unwrap_or(series.requested);
            if current == index {
                active_instance = Some((part_key, instance));
            }
        }
    } else {
        let part_key = part_for(video.origin.as_ref(), None, 0);
        active_instance = Some((
            part_key.clone(),
            bind_part(part_key, &video.path, &video.title, 0)?,
        ));
    }
    if selected && let Some((part, instance)) = active_instance {
        let device = device_id(tx)?;
        tx.execute(
            "INSERT INTO video_device_state(singleton, device_id, active_favorite_id, active_part_key, active_instance_id, player_revision, updated_ms) VALUES(1,?,?,?,?,0,?)
             ON CONFLICT(singleton) DO UPDATE SET device_id=excluded.device_id, active_favorite_id=excluded.active_favorite_id, active_part_key=excluded.active_part_key, active_instance_id=excluded.active_instance_id, updated_ms=excluded.updated_ms",
            params![device, favorite_id, part.as_str(), instance, created_ms],
        )?;
    }
    Ok(())
}

fn device_id(tx: &rusqlite::Connection) -> Result<String> {
    tx.query_row(
        "SELECT device_id FROM cloud_sync_identity WHERE singleton=1",
        [],
        |row| row.get(0),
    )
    .optional()?
    .context("设备身份缺失")
}

/// Parse legacy favorites without `Collection::validate`: migration must be
/// able to repair/represent old libraries that violate current uniqueness
/// rules (e.g. two favorites sharing one legacy path).
fn legacy_collection(
    settings: &std::collections::BTreeMap<String, String>,
) -> Result<Option<Collection>> {
    let Some(raw) = settings
        .get("video_favorites_v1")
        .filter(|raw| !raw.is_empty())
    else {
        return Ok(None);
    };
    let mut collection: Collection =
        serde_json::from_str(raw).context("视频收藏数据损坏，请保留资料目录后修复")?;
    if let Some(groups) = settings
        .get("video_groups_v1")
        .filter(|value| !value.is_empty())
        && let Ok(value) = serde_json::from_str::<Value>(groups)
    {
        collection.groups = value["names"]
            .as_array()
            .map(|names| {
                names
                    .iter()
                    .filter_map(|name| name.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(assignments) = value["assignments"].as_object() {
            for video in &mut collection.items {
                if let Some(group) = assignments.get(&video.id).and_then(Value::as_str) {
                    video.group = group.to_owned();
                }
            }
        }
    }
    Ok(Some(collection))
}

fn legacy_recent_collection(lib: &Library) -> Result<Option<Collection>> {
    let recent = lib.setting("recent_videos")?;
    recent_collection_from_raw(lib, &recent)
}

fn recent_collection_from_raw(lib: &Library, recent: &str) -> Result<Option<Collection>> {
    if recent.is_empty() {
        return Ok(None);
    }
    let paths: Vec<PathBuf> = serde_json::from_str(recent).context("旧视频列表损坏，未覆盖")?;
    let series = crate::bilibili::Series::load(lib).ok().flatten();
    let mut collection = Collection::default();
    for (index, path) in paths.into_iter().enumerate() {
        if !path.is_absolute() {
            continue;
        }
        let associated = series
            .as_ref()
            .filter(|series| {
                series
                    .parts
                    .iter()
                    .any(|part| part.path.as_ref().is_some_and(|part| part == &path))
            })
            .cloned();
        let title = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("旧视频 {index}"));
        collection.items.push(Video {
            id: format!("legacy-recent:{}", path.to_string_lossy()),
            path,
            title,
            series: associated,
            origin: None,
            keep_local: false,
            group: String::new(),
        });
    }
    Ok((!collection.items.is_empty()).then_some(collection))
}

/// Run the one-time legacy projection migration. `force` is for tests and
/// repair tooling; production opens skip it after `video_model_v1`.
pub fn migrate(lib: &Library, force: bool) -> Result<MigrationReport> {
    let mut report = MigrationReport::default();
    if !force && !lib.setting(MIGRATION_KEY)?.is_empty() {
        report.already_migrated = true;
        return Ok(report);
    }
    let db = lib.db()?;
    ensure_columns(&db)?;
    let initial = Collection::saved_settings(&db)?;
    let initial_collection = match legacy_collection(&initial) {
        Ok(Some(collection)) if !collection.items.is_empty() => Some(collection),
        Ok(Some(_)) | Ok(None) => match legacy_recent_collection(lib) {
            Ok(value) => value,
            Err(error) => {
                let raw = lib.setting("recent_videos").unwrap_or_default();
                let hash = hex::encode(Sha256::digest(raw.as_bytes()));
                db.execute(
                    "INSERT OR IGNORE INTO video_legacy_unresolved(import_namespace, kind, legacy_key, raw_sha256, candidate, error_code, created_ms) VALUES('phase-b', 'recent_videos', 'recent_videos', ?, '', 'BAD_RECENT_JSON', ?)",
                    params![hash, now_ms()],
                )?;
                let _ = error;
                report.unresolved += 1;
                None
            }
        },
        Err(error) => {
            let raw = initial
                .get("video_favorites_v1")
                .cloned()
                .unwrap_or_default();
            let hash = hex::encode(Sha256::digest(raw.as_bytes()));
            db.execute(
                "INSERT OR IGNORE INTO video_legacy_unresolved(import_namespace, kind, legacy_key, raw_sha256, candidate, error_code, created_ms) VALUES('phase-b', 'video_favorites', 'video_favorites_v1', ?, '', 'BAD_LEGACY_JSON', ?)",
                params![hash, now_ms()],
            )?;
            report.unresolved += 1;
            let _ = error;
            return Ok(report);
        }
    };
    if initial_collection.is_none() && !force {
        return Ok(report);
    }
    if !force {
        let checkpoint = db.query_row("PRAGMA wal_checkpoint(FULL)", [], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        if checkpoint.0 != 0 {
            anyhow::bail!("Phase B 检查点前 WAL 仍被其他连接占用");
        }
        let backup = lib.root.join("clarora.db.video-model-pre-v2");
        if !backup.exists() {
            let temporary = lib.root.join("clarora.db.video-model-pre-v2.tmp");
            fs::copy(lib.root.join("clarora.db"), &temporary)
                .context("无法保存 Phase B 升级前检查点")?;
            fs::rename(&temporary, &backup).context("无法发布 Phase B 升级前检查点")?;
        }
    }
    let tx = rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
        .context("begin immediate")?;
    if !force
        && tx
            .query_row(
                "SELECT value FROM app_settings WHERE key=?",
                params![MIGRATION_KEY],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .is_some_and(|value| !value.is_empty())
    {
        tx.commit()?;
        report.already_migrated = true;
        return Ok(report);
    }
    // Re-read under IMMEDIATE; the checkpoint is now pinned to this generation.
    let settings = Collection::saved_settings(&tx)?;
    let collection = match legacy_collection(&settings) {
        Ok(Some(collection)) if !collection.items.is_empty() => collection,
        Ok(Some(_)) | Ok(None) => {
            let recent: String = tx
                .query_row(
                    "SELECT value FROM app_settings WHERE key='recent_videos'",
                    [],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or_default();
            recent_collection_from_raw(lib, &recent)?.unwrap_or_default()
        }
        Err(error) => {
            let raw = settings
                .get("video_favorites_v1")
                .cloned()
                .unwrap_or_default();
            let hash = hex::encode(Sha256::digest(raw.as_bytes()));
            tx.execute(
                "INSERT OR IGNORE INTO video_legacy_unresolved(import_namespace, kind, legacy_key, raw_sha256, candidate, error_code, created_ms) VALUES('phase-b', 'video_favorites', 'video_favorites_v1', ?, '', 'BAD_LEGACY_JSON', ?)",
                params![hash, now_ms()],
            )?;
            tx.commit()?;
            report.unresolved += 1;
            let _ = error;
            return Ok(report);
        }
    };
    if collection.items.is_empty() && !force {
        tx.commit()?;
        return Ok(report);
    }
    for video in &collection.items {
        let selected = collection.selected.as_deref() == Some(video.id.as_str());
        migrate_video(&tx, video, selected, &mut report)?;
    }
    if let Some((table, rowid, parent, fkid)) = tx
        .query_row("PRAGMA foreign_key_check", [], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })
        .optional()?
    {
        anyhow::bail!("Phase B 迁移外键检查失败：{table} rowid={rowid} parent={parent} fk={fkid}");
    }
    migrate_legacy_subtitles(&tx, &mut report)?;
    migrate_legacy_qa(&tx, &mut report)?;
    migrate_legacy_progress(&tx, &mut report)?;
    migrate_last_video_position(&tx)?;
    tx.execute(
        "INSERT INTO app_settings(key, value) VALUES(?, '1') ON CONFLICT(key) DO UPDATE SET value='1'",
        params![MIGRATION_KEY],
    )?;
    tx.commit()?;
    Ok(report)
}

pub fn ensure_migrated(lib: &Library) -> Result<MigrationReport> {
    migrate(lib, false)
}

fn table_rows(db: &rusqlite::Connection, sql: &str, columns: &[&str]) -> Result<Vec<Value>> {
    let mut statement = db.prepare(sql)?;
    let mut rows = statement.query([])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let mut object = serde_json::Map::new();
        for (index, column) in columns.iter().enumerate() {
            let value = row.get_ref(index)?;
            let value = match value {
                rusqlite::types::ValueRef::Null => Value::Null,
                rusqlite::types::ValueRef::Integer(v) => json!(v),
                rusqlite::types::ValueRef::Real(v) => json!(v),
                rusqlite::types::ValueRef::Text(v) => json!(String::from_utf8_lossy(v)),
                rusqlite::types::ValueRef::Blob(v) => json!(hex::encode(v)),
            };
            object.insert((*column).into(), value);
        }
        out.push(Value::Object(object));
    }
    Ok(out)
}

/// Keep the typed graph in step with explicit collection writes. This is the
/// transitional B2 write-through path until Collection becomes a pure projection
/// in B4; existing favorites are not re-hashed on every UI save.
pub(crate) fn sync_in(db: &rusqlite::Connection, collection: &Collection) -> Result<()> {
    ensure_columns(db)?;
    let mut report = MigrationReport::default();
    let mut live = std::collections::BTreeSet::new();
    for video in &collection.items {
        live.insert(favorite_uuid(&video.id));
    }
    let existing: Vec<String> = {
        let mut statement = db.prepare("SELECT favorite_id FROM video_favorites")?;
        statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for favorite in existing {
        if !live.contains(&favorite) {
            let instances: Vec<String> = {
                let mut statement = db.prepare(
                    "SELECT DISTINCT instance_id FROM video_favorite_parts WHERE favorite_id=?",
                )?;
                statement
                    .query_map(params![favorite], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
            db.execute(
                "DELETE FROM video_favorites WHERE favorite_id=?",
                params![favorite],
            )?;
            db.execute(
                "UPDATE video_device_state SET active_favorite_id=NULL, active_part_key=NULL, active_instance_id=NULL WHERE active_favorite_id=?",
                params![favorite],
            )?;
            for instance in instances {
                let bound: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM video_favorite_parts WHERE instance_id=?)",
                    params![instance],
                    |row| row.get::<_, bool>(0),
                )?;
                if !bound {
                    db.execute(
                        "DELETE FROM video_locations WHERE instance_id=?",
                        params![instance],
                    )?;
                }
            }
        }
    }
    for video in &collection.items {
        let favorite_id = favorite_uuid(&video.id);
        live.insert(favorite_id.clone());
        let selected = collection.selected.as_deref() == Some(video.id.as_str());
        let exists = db
            .query_row(
                "SELECT 1 FROM video_favorites WHERE favorite_id=?",
                params![favorite_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if let Some(origin) = &source_of(video).0 {
            insert_origin(db, origin)?;
        }
        let needs_parts = exists && !favorite_has_all_parts(db, &favorite_id, video)?;
        if !exists || needs_parts {
            migrate_video(db, video, selected, &mut report).context("migrate video")?;
        }
        db.execute(
            "UPDATE video_favorites SET legacy_id=?, title=?, origin_json=?, series_json=?, platform=?, work_id=? WHERE favorite_id=?",
            params![
                video.id,
                video.title,
                video.origin.as_ref().map(serde_json::to_string).transpose()?,
                video.series.as_ref().map(serde_json::to_string).transpose()?,
                source_of(video).0.as_ref().map(|origin| origin.platform.clone()),
                source_of(video).0.as_ref().map(|origin| origin.work_id.clone()),
                favorite_id,
            ],
        ).with_context(|| format!("update favorite {} origin={:?}", favorite_id, video.origin))?;
        db.execute(
            "UPDATE video_instances SET retention=? WHERE instance_id IN (SELECT instance_id FROM video_favorite_parts WHERE favorite_id=?)",
            params![
                if video.keep_local { "protected" } else { "redownloadable" },
                favorite_id
            ],
        )?;
        db.execute(
            "DELETE FROM video_favorite_groups WHERE favorite_id=?",
            params![favorite_id],
        )
        .context("delete favorite group")?;
        if !video.group.is_empty() {
            db.execute(
                "INSERT OR IGNORE INTO video_favorite_groups(favorite_id, group_name) VALUES(?,?)",
                params![favorite_id, video.group],
            )
            .context("insert favorite group")?;
        }
        if selected {
            let part = if let Some(series) = &video.series {
                let index = series
                    .current
                    .unwrap_or(series.requested)
                    .min(series.parts.len().saturating_sub(1));
                series
                    .parts
                    .get(index)
                    .map(|part| PartKey::BilibiliPart(part.number))
                    .unwrap_or(PartKey::Single)
            } else {
                part_for(video.origin.as_ref(), None, 0)
            };
            let instance = db
                .query_row(
                    "SELECT instance_id FROM video_favorite_parts WHERE favorite_id=? AND part_key=? ORDER BY ord, part_key LIMIT 1",
                    params![favorite_id, part.as_str()],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
                .or_else(|| {
                    db.query_row(
                        "SELECT instance_id FROM video_favorite_parts WHERE favorite_id=? ORDER BY ord, part_key LIMIT 1",
                        params![favorite_id],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()
                    .ok()
                    .flatten()
                });
            if let Some(instance) = instance {
                let device = db
                    .query_row(
                        "SELECT device_id FROM cloud_sync_identity WHERE singleton=1",
                        [],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?;
                if let Some(device) = device {
                    db.execute(
                        "INSERT INTO video_device_state(singleton, device_id, active_favorite_id, active_part_key, active_instance_id, player_revision, updated_ms) VALUES(1,?,?,?,?,0,?)
                         ON CONFLICT(singleton) DO UPDATE SET active_favorite_id=excluded.active_favorite_id, active_part_key=excluded.active_part_key, active_instance_id=excluded.active_instance_id, updated_ms=excluded.updated_ms",
                        params![device, favorite_id, part.as_str(), instance, now_ms()],
                    ).context("update device state")?;
                }
            }
        }
        // Keep locations in step when the same binding was moved to a new path.
        update_locations(db, &favorite_id, video).context("update locations")?;
    }
    if collection.items.is_empty() {
        db.execute(
            "UPDATE video_device_state SET active_favorite_id=NULL, active_part_key=NULL, active_instance_id=NULL WHERE singleton=1",
            [],
        )?;
    } else {
        // A new library can use the typed projection once its favorites have no
        // ambiguous same-origin duplicates. Old ambiguous libraries keep the
        // legacy JSON path until an explicit migration resolves them.
        let ambiguous: bool = db.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM video_favorites
                WHERE platform IS NOT NULL
                GROUP BY platform, work_id
                HAVING COUNT(*) > 1
            )",
            [],
            |row| row.get(0),
        )?;
        if !ambiguous {
            db.execute(
                "INSERT INTO app_settings(key, value) VALUES(?, '1') ON CONFLICT(key) DO UPDATE SET value='1'",
                params![MIGRATION_KEY],
            )?;
        }
    }
    Ok(())
}

fn migrate_legacy_subtitles(
    tx: &rusqlite::Connection,
    _report: &mut MigrationReport,
) -> Result<()> {
    let locations: Vec<(String, String)> = {
        let mut statement = tx.prepare("SELECT instance_id, device_path FROM video_locations")?;
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (instance, path) in locations {
        let keys = [
            crate::video_subtitles::identity_key(Path::new(&path)).ok(),
            crate::video_subtitles::legacy_identity_key(Path::new(&path)).ok(),
        ];
        let value = keys.into_iter().flatten().find_map(|key| {
            tx.query_row(
                "SELECT value FROM app_settings WHERE key=?",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .filter(|value| !value.is_empty())
        });
        let Some(value) = value else {
            continue;
        };
        let new_key = format!("video_subtitles_instance_{instance}");
        tx.execute(
            "INSERT OR IGNORE INTO app_settings(key, value) VALUES(?,?)",
            params![new_key, value],
        )?;
    }
    Ok(())
}

fn material_context_hash(page: &str, material: &str) -> String {
    hex::encode(Sha256::digest(format!("{page}:{material}").as_bytes()))
}

/// Rewrite historical QA material-context hashes to the instance-bound hashes
/// used after B3. Only contexts that can be rebuilt from a local subtitle cache
/// are touched; ambiguous records keep their original value.
fn migrate_last_video_position(tx: &rusqlite::Connection) -> Result<()> {
    let raw: String = tx
        .query_row(
            "SELECT value FROM app_settings WHERE key='last_video_position'",
            [],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or_default();
    let Ok(value) = serde_json::from_str::<Value>(&raw) else {
        return Ok(());
    };
    let Some(path) = value["path"].as_str() else {
        return Ok(());
    };
    let canonical = Path::new(path)
        .canonicalize()
        .unwrap_or_else(|_| Path::new(path).to_path_buf())
        .to_string_lossy()
        .into_owned();
    let Some((favorite, part, instance)) = tx
        .query_row(
            "SELECT b.favorite_id,b.part_key,b.instance_id FROM video_locations l JOIN video_favorite_parts b ON b.instance_id=l.instance_id WHERE l.device_path IN (?,?) ORDER BY l.available DESC LIMIT 1",
            params![path, canonical],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
        )
        .optional()?
    else {
        return Ok(());
    };
    let device: Option<String> = tx
        .query_row(
            "SELECT device_id FROM cloud_sync_identity WHERE singleton=1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(device) = device {
        tx.execute(
            "INSERT INTO video_device_state(singleton, device_id, active_favorite_id, active_part_key, active_instance_id, player_revision, updated_ms) VALUES(1,?,?,?,?,0,?)
             ON CONFLICT(singleton) DO UPDATE SET active_favorite_id=excluded.active_favorite_id, active_part_key=excluded.active_part_key, active_instance_id=excluded.active_instance_id, updated_ms=excluded.updated_ms",
            params![device, favorite, part, instance, now_ms()],
        )?;
    }
    Ok(())
}

fn migrate_legacy_qa(tx: &rusqlite::Connection, report: &mut MigrationReport) -> Result<()> {
    let locations: Vec<(String, String)> = {
        let mut statement = tx.prepare("SELECT instance_id, device_path FROM video_locations")?;
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut mapping = std::collections::HashMap::new();
    let mut ambiguous = std::collections::HashSet::new();
    for (instance, path) in locations {
        let path = Path::new(&path);
        let Some(subtitle) = crate::video_subtitles::setting_for_path(tx, path)? else {
            continue;
        };
        let Ok(cues) = std::fs::read_to_string(&subtitle).map(|raw| crate::subtitles::parse(&raw))
        else {
            report.unresolved += 1;
            continue;
        };
        if cues.is_empty() {
            continue;
        }
        let scopes = std::iter::once(crate::video_qa::Scope::All)
            .chain((0..cues.len()).map(crate::video_qa::Scope::Cue));
        for scope in scopes {
            let Ok(old) = crate::video_qa::build(path, &cues, scope, 0., "") else {
                continue;
            };
            let Ok(new) =
                crate::video_qa::build_for_instance(path, &cues, scope, 0., "", &instance)
            else {
                continue;
            };
            let old_hash = material_context_hash("video", &old.key);
            let new_hash = material_context_hash("video", &new.key);
            if ambiguous.contains(&old_hash) {
                continue;
            }
            if let Some(previous) = mapping.get(&old_hash).cloned()
                && previous != new_hash
            {
                mapping.remove(&old_hash);
                ambiguous.insert(old_hash.clone());
                report.unresolved += 1;
                tx.execute(
                    "INSERT OR IGNORE INTO video_legacy_unresolved(import_namespace, kind, legacy_key, raw_sha256, candidate, error_code, created_ms) VALUES('phase-b','qa_context',?,?,'','AMBIGUOUS_QA_CONTEXT',?)",
                    params![old_hash, hex::encode(Sha256::digest(instance.as_bytes())), now_ms()],
                )?;
            } else {
                mapping.insert(old_hash, new_hash);
            }
        }
    }
    if mapping.is_empty() {
        return Ok(());
    }
    let mut drafts = Vec::new();
    {
        let mut statement = tx.prepare("SELECT id, payload FROM ai_records WHERE kind='chat'")?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, payload) in rows {
            let Ok(mut value) = serde_json::from_str::<Value>(&payload) else {
                continue;
            };
            let Some(context) = value["context"].as_str() else {
                continue;
            };
            let Some(mapped) = mapping.get(context) else {
                continue;
            };
            value["context"] = json!(mapped);
            tx.execute(
                "UPDATE ai_records SET payload=? WHERE id=?",
                params![serde_json::to_string(&value)?, id],
            )?;
        }
    }
    for row in {
        let mut statement =
            tx.prepare("SELECT key, value FROM app_settings WHERE key LIKE 'chat_draft_%'")?;
        statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    } {
        let (key, value) = row;
        let Some(old) = key.strip_prefix("chat_draft_") else {
            continue;
        };
        if let Some(new) = mapping.get(old) {
            drafts.push((format!("chat_draft_{new}"), old.to_owned(), value));
        }
    }
    for (new_key, old, value) in drafts {
        tx.execute(
            "DELETE FROM app_settings WHERE key=?",
            params![format!("chat_draft_{old}")],
        )?;
        tx.execute(
            "INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![new_key, value],
        )?;
    }
    Ok(())
}

fn migrate_legacy_progress(tx: &rusqlite::Connection, report: &mut MigrationReport) -> Result<()> {
    let raw: String = tx
        .query_row(
            "SELECT value FROM app_settings WHERE key='video_progress_v1'",
            [],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or_default();
    if raw.is_empty() {
        return Ok(());
    }
    let Ok(mut state) = serde_json::from_str::<Value>(&raw) else {
        report.unresolved += 1;
        tx.execute(
            "INSERT OR IGNORE INTO video_legacy_unresolved(import_namespace, kind, legacy_key, raw_sha256, candidate, error_code, created_ms) VALUES('phase-b','video_progress','video_progress_v1',?,'','BAD_PROGRESS_JSON',?)",
            params![hex::encode(Sha256::digest(raw.as_bytes())), now_ms()],
        )?;
        return Ok(());
    };
    let Some(items) = state.get_mut("items").and_then(Value::as_object_mut) else {
        return Ok(());
    };
    let mut mapped = serde_json::Map::new();
    for (key, value) in std::mem::take(items) {
        if key.starts_with("vp:v2:") {
            mapped.insert(key, value);
            continue;
        }
        let new_key = if let Some(rest) = key.strip_prefix("v:") {
            if let Some((favorite, part)) = rest.rsplit_once(':') {
                let candidates = match part.parse::<u32>().ok() {
                    Some(0) => vec![
                        PartKey::Single,
                        PartKey::BilibiliPart(1),
                        PartKey::MediaIndex(1),
                    ],
                    Some(number) => vec![PartKey::BilibiliPart(number)],
                    None => Vec::new(),
                };
                let mut mapped = None;
                for candidate in candidates {
                    if let Some(token) = target_token_in(tx, favorite, &candidate)? {
                        mapped = Some(format!(
                            "vp:v2:{}:{}:{}",
                            favorite_uuid(favorite),
                            candidate,
                            token.instance_id
                        ));
                        break;
                    }
                }
                mapped
            } else {
                None
            }
        } else if let Some(path) = key.strip_prefix("f:") {
            let canonical = Path::new(path)
                .canonicalize()
                .unwrap_or_else(|_| Path::new(path).to_path_buf())
                .to_string_lossy()
                .into_owned();
            let count: i64 = tx.query_row(
                "SELECT COUNT(*) FROM video_locations WHERE device_path IN (?,?)",
                params![path, canonical],
                |row| row.get(0),
            )?;
            if count > 1 {
                None
            } else {
                instance_for_path_in(tx, Path::new(path))?.and_then(|instance| {
                    let favorite = favorite_for_instance(tx, &instance).ok().flatten()?;
                    instance_part_binding(tx, &instance)
                        .ok()
                        .flatten()
                        .map(|part| format!("vp:v2:{favorite}:{part}:{instance}"))
                })
            }
        } else {
            None
        };
        if let Some(new_key) = new_key {
            mapped.insert(new_key, value);
        } else {
            mapped.insert(key, value);
            report.unresolved += 1;
        }
    }
    *items = mapped;
    if let Some(parts) = state.get_mut("parts").and_then(Value::as_object_mut) {
        let mut mapped = serde_json::Map::new();
        for (key, value) in std::mem::take(parts) {
            if key.starts_with("parts:v2:") {
                mapped.insert(key, value);
                continue;
            }
            if let Some(base) = key.strip_prefix("s:") {
                if let Ok(Some(favorite)) = favorite_for_series(tx, base) {
                    mapped.insert(format!("parts:v2:{}", favorite), value);
                } else {
                    report.unresolved += 1;
                    mapped.insert(key, value);
                }
            } else {
                mapped.insert(key, value);
            }
        }
        *parts = mapped;
    }
    tx.execute(
        "UPDATE app_settings SET value=? WHERE key='video_progress_v1'",
        params![serde_json::to_string(&state)?],
    )?;
    Ok(())
}

fn instance_part_in(db: &rusqlite::Connection, instance: &str) -> Result<Option<PartKey>> {
    db.query_row(
        "SELECT part_key FROM video_instances WHERE instance_id=?",
        params![instance],
        |row| row.get::<_, Option<String>>(0),
    )
    .optional()?
    .flatten()
    .map(|value| PartKey::parse(&value))
    .transpose()
}

fn instance_part_binding(db: &rusqlite::Connection, instance: &str) -> Result<Option<PartKey>> {
    if let Some(part) = instance_part_in(db, instance)? {
        return Ok(Some(part));
    }
    db.query_row(
        "SELECT part_key FROM video_favorite_parts WHERE instance_id=? ORDER BY rowid DESC LIMIT 1",
        params![instance],
        |row| row.get::<_, String>(0),
    )
    .optional()?
    .map(|value| PartKey::parse(&value))
    .transpose()
}

fn favorite_for_instance(db: &rusqlite::Connection, instance: &str) -> Result<Option<String>> {
    db.query_row(
        "SELECT favorite_id FROM video_favorite_parts WHERE instance_id=? ORDER BY rowid DESC LIMIT 1",
        params![instance],
        |row| row.get(0),
    )
    .optional()
    .map_err(Into::into)
}

fn favorite_for_series(db: &rusqlite::Connection, base: &str) -> Result<Option<String>> {
    let work_id = crate::process::normalize_bilibili(base)
        .unwrap_or_else(|_| base.into())
        .rsplit('/')
        .next()
        .unwrap_or(base)
        .to_owned();
    let ids: Vec<String> = {
        let mut statement = db.prepare(
            "SELECT favorite_id FROM video_favorites WHERE platform='bilibili' AND work_id=? ORDER BY created_ms",
        )?;
        statement
            .query_map(params![work_id], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    // Ambiguous legacy anchors are left unmapped instead of picking one.
    Ok((ids.len() == 1).then(|| ids[0].clone()))
}

fn favorite_has_all_parts(
    db: &rusqlite::Connection,
    favorite: &str,
    video: &Video,
) -> Result<bool> {
    let expected: Vec<PartKey> = if let Some(series) = &video.series {
        series
            .parts
            .iter()
            .filter(|part| part.path.is_some())
            .map(|part| PartKey::BilibiliPart(part.number))
            .collect()
    } else {
        vec![part_for(video.origin.as_ref(), None, 0)]
    };
    for part in expected {
        let found: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM video_favorite_parts WHERE favorite_id=? AND part_key=?)",
            params![favorite, part.as_str()],
            |row| row.get(0),
        )?;
        if !found {
            return Ok(false);
        }
    }
    Ok(true)
}

fn update_locations(db: &rusqlite::Connection, favorite: &str, video: &Video) -> Result<()> {
    let mut paths = Vec::new();
    if let Some(series) = &video.series {
        for part in &series.parts {
            if let Some(path) = &part.path {
                paths.push((PartKey::BilibiliPart(part.number), path.clone()));
            }
        }
    } else {
        paths.push((part_for(video.origin.as_ref(), None, 0), video.path.clone()));
    }
    for (part, path) in paths {
        if let Some(instance) = db
            .query_row(
                "SELECT instance_id FROM video_favorite_parts WHERE favorite_id=? AND part_key=? ORDER BY rowid DESC LIMIT 1",
                params![favorite, part.as_str()],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        {
            let canonical = path.canonicalize().unwrap_or(path);
            // A path can only have one device location. If a stale/orphan row
            // occupies the target path, detach it before moving this instance.
            let occupied: Option<String> = db
                .query_row(
                    "SELECT instance_id FROM video_locations WHERE device_path=? AND instance_id<>?",
                    params![canonical.to_string_lossy(), instance],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(other) = occupied {
                let bound: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM video_favorite_parts WHERE instance_id=?)",
                    params![other],
                    |row| row.get(0),
                )?;
                if bound {
                    // Another live favorite owns this path; do not steal it.
                    continue;
                }
                db.execute(
                    "DELETE FROM video_locations WHERE device_path=? AND instance_id=?",
                    params![canonical.to_string_lossy(), other],
                )?;
            }
            let changed = db.execute(
                "UPDATE video_locations SET device_path=?, available=?, verified=0, file_sha256=NULL, length=NULL, updated_ms=? WHERE instance_id=? AND device_path<>?",
                params![canonical.to_string_lossy(), u8::from(canonical.is_file()), now_ms(), instance, canonical.to_string_lossy()],
            )?;
            db.execute(
                "UPDATE video_locations SET available=?, updated_ms=? WHERE instance_id=?",
                params![u8::from(canonical.is_file()), now_ms(), instance],
            )?;
            if changed > 0 {
                db.execute(
                    "UPDATE video_favorite_parts SET binding_revision=? WHERE favorite_id=? AND part_key=? AND instance_id=?",
                    params![format!("bind:{}", uuid::Uuid::new_v4()), favorite, part.as_str(), instance],
                )?;
            }
        }
    }
    Ok(())
}

/// True when this library came through the one-time legacy migration.
pub fn has_legacy_migration(lib: &Library) -> bool {
    !lib.setting(MIGRATION_KEY).unwrap_or_default().is_empty()
}

fn ensure_columns(db: &rusqlite::Connection) -> Result<()> {
    for (table, column, kind) in [
        ("video_favorites", "legacy_id", "TEXT"),
        ("video_favorites", "origin_json", "TEXT"),
        ("video_favorites", "series_json", "TEXT"),
    ] {
        let has = {
            let mut statement = db.prepare(&format!("PRAGMA table_info({table})"))?;
            statement
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .iter()
                .any(|name| name == column)
        };
        if !has {
            db.execute(
                &format!("ALTER TABLE {table} ADD COLUMN {column} {kind}"),
                [],
            )?;
        }
    }
    db.execute_batch(
        "DROP INDEX IF EXISTS video_locations_path;
         CREATE INDEX IF NOT EXISTS video_locations_device_path ON video_locations(device_path);",
    )?;
    Ok(())
}

/// Read-only `Collection` projection from the typed graph after B2 migration.
/// Legacy IDs are retained for progress/QA compatibility until B4's v2 keys.
pub fn projection(lib: &Library) -> Result<Option<Collection>> {
    if !has_legacy_migration(lib) {
        return Ok(None);
    }
    let db = lib.db()?;
    ensure_columns(&db)?;
    let mut collection = Collection::default();
    let mut favorites = db.prepare(
        "SELECT favorite_id, legacy_id, origin_json, series_json, title FROM video_favorites ORDER BY created_ms, favorite_id",
    )?;
    let mut rows = favorites.query([])?;
    while let Some(row) = rows.next()? {
        let favorite: String = row.get(0)?;
        let legacy_id: String = row
            .get::<_, Option<String>>(1)?
            .unwrap_or_else(|| favorite.clone());
        let mut origin: Option<Origin> = row
            .get::<_, Option<String>>(2)?
            .map(|raw| serde_json::from_str(&raw))
            .transpose()?;
        let mut series: Option<bilibili::Series> = row
            .get::<_, Option<String>>(3)?
            .map(|raw| serde_json::from_str(&raw))
            .transpose()?;
        let title: String = row.get(4)?;
        let group: String = db
            .query_row(
                "SELECT group_name FROM video_favorite_groups WHERE favorite_id=?",
                params![favorite],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_default();
        let keep_local: bool = db
            .query_row(
                "SELECT retention FROM video_instances i JOIN video_favorite_parts b ON b.instance_id=i.instance_id WHERE b.favorite_id=? LIMIT 1",
                params![favorite],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .is_some_and(|retention| retention == "protected");
        if let Some(series) = &mut series {
            for part in &mut series.parts {
                let part_key = PartKey::BilibiliPart(part.number);
                if let Some(path) = location_for_binding(&db, &favorite, &part_key)? {
                    part.path = Some(path);
                }
            }
            if let Some(current) = db
                .query_row(
                    "SELECT active_part_key FROM video_device_state WHERE singleton=1 AND active_favorite_id=?",
                    params![favorite],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten()
                .and_then(|key| PartKey::parse(&key).ok())
                .and_then(|key| match key {
                    PartKey::BilibiliPart(n) => (n as usize).checked_sub(1),
                    _ => None,
                })
            {
                series.current = Some(current);
            }
        }
        let path = if let Some(series) = &series {
            series
                .parts
                .get(series.current.unwrap_or(series.requested))
                .and_then(|part| part.path.clone())
                .unwrap_or_default()
        } else {
            let part = part_for(origin.as_ref(), None, 0);
            location_for_binding(&db, &favorite, &part)?
                .or_else(|| {
                    db.query_row(
                        "SELECT l.device_path FROM video_favorite_parts b JOIN video_locations l ON l.instance_id=b.instance_id WHERE b.favorite_id=? ORDER BY l.available DESC, b.ord LIMIT 1",
                        params![favorite],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()
                    .ok()
                    .flatten()
                    .map(PathBuf::from)
                })
                .unwrap_or_default()
        };
        if origin.is_none() {
            origin = series
                .as_ref()
                .and_then(|series| {
                    let index = series.current.unwrap_or(series.requested);
                    Origin::from_bilibili_series(series, index).ok()
                })
                .or_else(|| Origin::from_cached_path(&path));
        }
        let path = if path.as_os_str().is_empty() {
            origin
                .as_ref()
                .and_then(|origin| origin.restore_path(lib).ok())
                .unwrap_or_else(|| {
                    lib.root
                        .join("downloads")
                        .join("unbound")
                        .join(format!("{favorite}.mp4"))
                })
        } else {
            path
        };
        collection.items.push(Video {
            id: legacy_id,
            path,
            title,
            series,
            origin,
            keep_local,
            group,
        });
    }
    let selected_favorite: Option<String> = db
        .query_row(
            "SELECT active_favorite_id FROM video_device_state WHERE singleton=1",
            [],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten();
    collection.selected = if let Some(favorite) = selected_favorite {
        db.query_row(
            "SELECT legacy_id FROM video_favorites WHERE favorite_id=?",
            params![favorite],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .map(|legacy| legacy.unwrap_or(favorite))
    } else {
        None
    };
    let groups = lib.setting("video_groups_v1")?;
    if !groups.is_empty()
        && let Ok(value) = serde_json::from_str::<Value>(&groups)
        && let Some(names) = value["names"].as_array()
    {
        collection.groups = names
            .iter()
            .filter_map(|name| name.as_str().map(str::to_owned))
            .collect();
    }
    Ok(Some(collection))
}

pub(crate) fn referenced_locations(lib: &Library) -> Result<Vec<PathBuf>> {
    let db = lib.db()?;
    let mut statement = db.prepare(
        "SELECT device_path FROM video_locations
         WHERE instance_id IN (
             SELECT instance_id FROM video_favorite_parts
             UNION SELECT active_instance_id FROM video_device_state WHERE singleton=1
         )",
    )?;
    Ok(statement
        .query_map([], |row| row.get::<_, String>(0).map(PathBuf::from))?
        .collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn mark_location_missing(lib: &Library, path: &Path, normalized: &Path) -> Result<()> {
    let db = lib.db()?;
    let match_path = if cfg!(windows) {
        "device_path COLLATE NOCASE IN (?1, ?2)"
    } else {
        "device_path IN (?1, ?2)"
    };
    db.execute(
        &format!(
            "UPDATE video_locations SET available=0,verified=0,updated_ms=?3 WHERE {match_path}"
        ),
        params![
            path.to_string_lossy(),
            normalized.to_string_lossy(),
            chrono::Utc::now().timestamp_millis()
        ],
    )?;
    Ok(())
}

fn location_for_binding(
    db: &rusqlite::Connection,
    favorite: &str,
    part: &PartKey,
) -> Result<Option<PathBuf>> {
    db.query_row(
        "SELECT l.device_path FROM video_favorite_parts b JOIN video_locations l ON l.instance_id=b.instance_id WHERE b.favorite_id=? AND b.part_key=? ORDER BY l.available DESC, l.verified DESC, l.updated_ms DESC LIMIT 1",
        params![favorite, part.as_str()],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .map(|path| path.map(PathBuf::from))
    .map_err(Into::into)
}

/// Read the typed graph for review fixtures and the future projection.
pub fn graph(lib: &Library) -> Result<Value> {
    let db = lib.db()?;
    Ok(json!({
        "origins": table_rows(&db, "SELECT platform, work_id FROM video_origins ORDER BY platform, work_id", &["platform","work_id"])?,
        "parts": table_rows(&db, "SELECT platform, work_id, part_key, title, ord FROM video_parts ORDER BY platform, work_id, ord", &["platform","work_id","part_key","title","ord"])?,
        "instances": table_rows(&db, "SELECT instance_id, platform, work_id, part_key, expected_sha256, expected_length, retention, provenance FROM video_instances ORDER BY instance_id", &["instance_id","platform","work_id","part_key","expected_sha256","expected_length","retention","provenance"])?,
        "favorites": table_rows(&db, "SELECT favorite_id, platform, work_id, title FROM video_favorites ORDER BY favorite_id", &["favorite_id","platform","work_id","title"])?,
        "bindings": table_rows(&db, "SELECT favorite_id, part_key, instance_id, label, ord FROM video_favorite_parts ORDER BY favorite_id, ord", &["favorite_id","part_key","instance_id","label","ord"])?,
        "device": table_rows(&db, "SELECT device_id, active_favorite_id, active_part_key, active_instance_id, player_revision FROM video_device_state WHERE singleton=1", &["device_id","active_favorite_id","active_part_key","active_instance_id","player_revision"])?,
        "locations": table_rows(&db, "SELECT location_id, instance_id, device_path, file_sha256, length, available, verified FROM video_locations ORDER BY instance_id", &["location_id","instance_id","device_path","file_sha256","length","available","verified"])?,
        "unresolved": table_rows(&db, "SELECT import_namespace, kind, legacy_key, raw_sha256, candidate, error_code FROM video_legacy_unresolved ORDER BY import_namespace, kind, legacy_key", &["import_namespace","kind","legacy_key","raw_sha256","candidate","error_code"])?,
    }))
}

/// Resolve an instance UUID for a currently projected media path, preferring the
/// active device binding. Used by B3 before falling back to legacy path keys.
pub fn instance_for_path_in(db: &rusqlite::Connection, path: &Path) -> Result<Option<String>> {
    let normalized = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if let Some(instance) = db
        .query_row(
            "SELECT instance_id FROM video_locations WHERE device_path=? ORDER BY verified DESC, updated_ms DESC LIMIT 1",
            params![normalized.to_string_lossy()],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    {
        return Ok(Some(instance));
    }
    Ok(None)
}

pub fn instance_for_path(lib: &Library, path: &Path) -> Result<Option<String>> {
    let db = lib.db()?;
    let normalized = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if let Some(instance) = instance_for_path_in(&db, path)? {
        return Ok(Some(instance));
    }
    if let Some(instance) = db
        .query_row(
            "SELECT instance_id FROM video_locations WHERE device_path=? ORDER BY verified DESC, updated_ms DESC LIMIT 1",
            params![normalized.to_string_lossy()],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    {
        return Ok(Some(instance));
    }
    let Some(favorite_id) = db
        .query_row(
            "SELECT active_favorite_id FROM video_device_state WHERE singleton=1 AND active_favorite_id IS NOT NULL",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let settings = Collection::saved_settings(&db)?;
    let Some(collection) = Collection::from_settings(&settings)? else {
        return Ok(None);
    };
    let Some(video) = collection.items.iter().find(|video| {
        video
            .path
            .canonicalize()
            .unwrap_or_else(|_| video.path.clone())
            == normalized
            || video.series.as_ref().is_some_and(|series| {
                series.parts.iter().any(|part| {
                    part.path.as_ref().is_some_and(|part| {
                        part.canonicalize().unwrap_or_else(|_| part.clone()) == normalized
                    })
                })
            })
    }) else {
        return Ok(None);
    };
    let part = if let Some(series) = &video.series {
        let index = series
            .parts
            .iter()
            .position(|part| {
                part.path.as_ref().is_some_and(|path| {
                    path.canonicalize().unwrap_or_else(|_| path.clone()) == normalized
                })
            })
            .or(series.current)
            .unwrap_or(0);
        part_for(video.origin.as_ref(), Some(series), index)
    } else {
        part_for(video.origin.as_ref(), None, 0)
    };
    db.query_row(
        "SELECT instance_id FROM video_favorite_parts WHERE favorite_id=? AND part_key=? LIMIT 1",
        params![favorite_id, part.as_str()],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .map_err(Into::into)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TargetToken {
    pub favorite_id: String,
    pub part: PartKey,
    pub instance_id: String,
    pub binding_revision: String,
}

/// Fixed task target captured before a download/subtitle/translation task.
pub fn target_token(
    lib: &Library,
    favorite_id: &str,
    part: &PartKey,
) -> Result<Option<TargetToken>> {
    let db = lib.db()?;
    target_token_in(&db, favorite_id, part)
}

pub(crate) fn target_token_in(
    db: &rusqlite::Connection,
    favorite_id: &str,
    part: &PartKey,
) -> Result<Option<TargetToken>> {
    db.query_row(
        "SELECT instance_id, binding_revision FROM video_favorite_parts WHERE favorite_id=? AND part_key=? ORDER BY rowid DESC LIMIT 1",
        params![favorite_uuid(favorite_id), part.as_str()],
        |row| {
            Ok(TargetToken {
                favorite_id: favorite_uuid(favorite_id),
                part: part.clone(),
                instance_id: row.get(0)?,
                binding_revision: row.get(1)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

/// Capture the typed target for a concrete media path before starting a job.
pub fn target_for_path(
    lib: &Library,
    favorite_id: &str,
    path: &Path,
) -> Result<Option<TargetToken>> {
    let db = lib.db()?;
    let normalized = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let row = db
        .query_row(
            "SELECT b.part_key, b.instance_id, b.binding_revision FROM video_locations l JOIN video_favorite_parts b ON b.instance_id=l.instance_id WHERE b.favorite_id=? AND l.device_path=? LIMIT 1",
            params![favorite_uuid(favorite_id), normalized.to_string_lossy()],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
        )
        .optional()?;
    let Some((part, instance_id, binding_revision)) = row else {
        return Ok(None);
    };
    Ok(Some(TargetToken {
        favorite_id: favorite_uuid(favorite_id),
        part: PartKey::parse(&part)?,
        instance_id,
        binding_revision,
    }))
}

/// Ensure a favorite part has a typed binding before a background task starts.
/// Undownloaded Bilibili parts still get a stable empty slot, so the task cannot
/// fall back to writing by `Series.base` or current selection.
pub fn ensure_target_slot(
    lib: &Library,
    favorite_id: &str,
    part: &PartKey,
    slot_path: &Path,
) -> Result<TargetToken, String> {
    let favorite = favorite_uuid(favorite_id);
    let db = lib.db().map_err(|error| error.to_string())?;
    let tx = rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
        .map_err(|error| error.to_string())?;
    if let Some(token) = target_token_in(&tx, &favorite, part).map_err(|error| error.to_string())? {
        tx.commit().map_err(|error| error.to_string())?;
        return Ok(token);
    }
    let (platform, work_id, title): (Option<String>, Option<String>, String) = tx
        .query_row(
            "SELECT platform, work_id, COALESCE(
                (SELECT title FROM video_parts p WHERE p.platform=video_favorites.platform AND p.work_id=video_favorites.work_id AND p.part_key=? LIMIT 1),
                ''
            ) FROM video_favorites WHERE favorite_id=?",
            params![part.as_str(), favorite],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "TASK_TARGET_NOT_READY".to_string())?;
    let origin_part = match (&platform, &work_id) {
        (Some(platform), Some(work_id)) => Some(OriginPart {
            origin: OriginKey {
                platform: platform.clone(),
                work_id: work_id.clone(),
            },
            part: part.clone(),
        }),
        _ => None,
    };
    if let Some(origin_part) = &origin_part {
        insert_part(
            &tx,
            &origin_part.origin,
            &origin_part.part,
            &title,
            match part {
                PartKey::BilibiliPart(number) => *number,
                _ => 0,
            },
        )
        .map_err(|error| error.to_string())?;
    }
    let discriminator = format!("slot:{}", slot_path.to_string_lossy());
    let instance_id = stable_instance_id(&favorite, part, &discriminator);
    insert_instance(
        &tx,
        &MediaInstance {
            instance_id: instance_id.clone(),
            origin_part,
            expected_sha256: None,
            expected_length: None,
            retention: "redownloadable".into(),
            provenance: "target_slot".into(),
            attachment_id: None,
            locator_id: None,
        },
    )
    .map_err(|error| error.to_string())?;
    tx.execute(
        "INSERT OR IGNORE INTO video_favorite_parts(favorite_id, part_key, instance_id, label, ord, binding_revision) VALUES(?,?,?,?,?,?)",
        params![favorite, part.as_str(), instance_id, title, 0, legacy_revision()],
    )
    .map_err(|error| error.to_string())?;
    let token = target_token_in(&tx, &favorite, part)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "TASK_TARGET_NOT_READY".to_string())?;
    tx.commit().map_err(|error| error.to_string())?;
    Ok(token)
}

/// TOCTOU-safe completion check for a background task.
pub fn target_is_current(lib: &Library, expected: &TargetToken) -> bool {
    matches!(
        target_token(lib, &expected.favorite_id, &expected.part),
        Ok(Some(actual)) if &actual == expected
    )
}

/// Install a completed download into the exact instance captured by TargetToken.
pub fn install_download(lib: &Library, expected: &TargetToken, path: &Path) -> Result<bool> {
    install_download_at(lib, expected, path, None)
}

/// Install a completed download and atomically publish it at `slot` after all
/// target/conflict/digest checks pass. The file is never moved before validation.
pub fn install_download_at(
    lib: &Library,
    expected: &TargetToken,
    source: &Path,
    slot: Option<&Path>,
) -> Result<bool> {
    let db = lib.db()?;
    let canonical = source
        .canonicalize()
        .unwrap_or_else(|_| source.to_path_buf());
    let destination = slot.unwrap_or(source).to_path_buf();
    let mut destination = match (destination.parent(), destination.file_name()) {
        (Some(parent), Some(name)) => parent
            .canonicalize()
            .map(|parent| parent.join(name))
            .unwrap_or_else(|_| destination.clone()),
        _ => destination.clone(),
    };
    let digest = digest_file(&canonical);
    let tx = rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)?;
    let current = target_token_in(&tx, &expected.favorite_id, &expected.part)?;
    if current.as_ref() != Some(expected) {
        return Ok(false);
    }
    let Some((sha256, length, _verified)) = digest
        .as_ref()
        .map(|(sha, length)| (Some(sha.clone()), Some(*length), 1_u8))
    else {
        return Ok(false);
    };
    let occupied = {
        let mut statement = tx.prepare(
            "SELECT instance_id FROM video_locations WHERE device_path=? AND instance_id<>?",
        )?;
        statement
            .query_map(
                params![destination.to_string_lossy(), expected.instance_id],
                |row| row.get::<_, String>(0),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for other in occupied {
        let bound: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM video_favorite_parts WHERE instance_id=?)",
            params![other],
            |row| row.get(0),
        )?;
        if bound {
            return Ok(false);
        }
        tx.execute(
            "DELETE FROM video_locations WHERE device_path=? AND instance_id=?",
            params![destination.to_string_lossy(), other],
        )?;
    }
    let (expected_sha, expected_length): (Option<String>, Option<i64>) = tx.query_row(
        "SELECT expected_sha256, expected_length FROM video_instances WHERE instance_id=?",
        params![expected.instance_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if let Some(expected_sha) = expected_sha
        && expected_sha != sha256.as_deref().unwrap_or_default()
    {
        return Ok(false);
    }
    if let Some(expected_length) = expected_length
        && expected_length as u64 != length.unwrap_or_default()
    {
        return Ok(false);
    }
    // Publish the verified bytes only after every check has passed. On Unix
    // rename replaces the destination atomically; Windows needs the old slot
    // removed first because it cannot replace a live file.
    if canonical != destination {
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
            if let Some(name) = destination.file_name()
                && let Ok(parent) = parent.canonicalize()
            {
                destination = parent.join(name);
            }
        }
        #[cfg(windows)]
        let backup = if destination.exists() {
            let backup = destination.with_file_name(format!(".backup-{}", Uuid::new_v4()));
            std::fs::rename(&destination, &backup)?;
            Some(backup)
        } else {
            None
        };
        if let Err(_rename_error) = std::fs::rename(&canonical, &destination) {
            // Cross-device fallback: copy next to the destination, then publish
            // by a same-directory rename so readers never see a partial file.
            #[cfg(unix)]
            if _rename_error.raw_os_error() == Some(18) {
                let temporary = destination.with_file_name(format!(".incoming-{}", Uuid::new_v4()));
                let published = std::fs::copy(&canonical, &temporary)
                    .and_then(|_| std::fs::rename(&temporary, &destination));
                if let Err(error) = published {
                    let _ = std::fs::remove_file(&temporary);
                    return Err(error.into());
                }
                let _ = std::fs::remove_file(&canonical);
            } else {
                return Err(_rename_error.into());
            }
            #[cfg(windows)]
            {
                let temporary = destination.with_file_name(format!(".incoming-{}", Uuid::new_v4()));
                let published = std::fs::copy(&canonical, &temporary)
                    .and_then(|_| std::fs::rename(&temporary, &destination));
                if let Err(error) = published {
                    let _ = std::fs::remove_file(&temporary);
                    if let Some(backup) = &backup {
                        let _ = std::fs::rename(backup, &destination);
                    }
                    return Err(error.into());
                }
                let _ = std::fs::remove_file(&canonical);
                #[cfg(windows)]
                if let Some(backup) = &backup {
                    let _ = std::fs::remove_file(backup);
                }
            }
            #[cfg(not(any(unix, windows)))]
            {
                return Err(_rename_error.into());
            }
        }
        #[cfg(windows)]
        if let Some(backup) = &backup {
            let _ = std::fs::remove_file(backup);
        }
    }
    // Record the first observed byte promise on the typed instance; later
    // completions must match it.
    tx.execute(
        "UPDATE video_instances SET expected_sha256=COALESCE(expected_sha256,?), expected_length=COALESCE(expected_length,?), attachment_id=COALESCE(attachment_id,?) WHERE instance_id=?",
        params![sha256, length, sha256, expected.instance_id],
    )?;
    tx.execute(
        "DELETE FROM video_locations WHERE instance_id=?",
        params![expected.instance_id],
    )?;
    let location_id = Uuid::new_v5(
        &NS_LEGACY_INSTANCE,
        format!(
            "location\0{}\0{}",
            expected.instance_id,
            destination.to_string_lossy()
        )
        .as_bytes(),
    )
    .to_string();
    tx.execute(
        "INSERT INTO video_locations(location_id, instance_id, device_path, file_sha256, length, available, verified, updated_ms) VALUES(?,?,?,?,?,?,?,?)",
        params![location_id, expected.instance_id, destination.to_string_lossy(), sha256, length, 1_u8, 1_u8, now_ms()],
    )?;
    tx.commit()?;
    Ok(true)
}

/// Versioned playback key for the current projection. The legacy `v:` key is
/// kept as a compatibility alias until Phase C.
pub fn progress_key_for_path(
    lib: &Library,
    collection: &Collection,
    path: &Path,
) -> Result<Option<String>> {
    let active = active_favorite_legacy(lib)?;
    let selected = collection.selected.as_deref();
    let Some(video) = collection
        .items
        .iter()
        .filter(|video| video.contains(path))
        .min_by_key(|video| {
            if Some(video.id.as_str()) == active.as_deref() {
                0
            } else if Some(video.id.as_str()) == selected {
                1
            } else {
                2
            }
        })
    else {
        return Ok(None);
    };
    progress_key_for_video(lib, video, path)
}

fn active_favorite_legacy(lib: &Library) -> Result<Option<String>> {
    let db = lib.db()?;
    let active: Option<String> = db
        .query_row(
            "SELECT active_favorite_id FROM video_device_state WHERE singleton=1",
            [],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let Some(favorite) = active else {
        return Ok(None);
    };
    Ok(db
        .query_row(
            "SELECT legacy_id FROM video_favorites WHERE favorite_id=?",
            params![favorite],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .map(|legacy| legacy.unwrap_or(favorite)))
}

pub fn progress_key_for_video(lib: &Library, video: &Video, path: &Path) -> Result<Option<String>> {
    let normalized = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let part = if let Some(series) = &video.series {
        let index = series
            .parts
            .iter()
            .position(|part| {
                part.path.as_ref().is_some_and(|part| {
                    part.canonicalize().unwrap_or_else(|_| part.clone()) == normalized
                })
            })
            .or(series.current)
            .unwrap_or(0);
        part_for(video.origin.as_ref(), Some(series), index)
    } else {
        part_for(video.origin.as_ref(), None, 0)
    };
    let Some(token) = target_token(lib, &video.id, &part)? else {
        return Ok(None);
    };
    Ok(Some(format!(
        "vp:v2:{}:{}:{}",
        favorite_uuid(&video.id),
        part,
        token.instance_id
    )))
}

/// Versioned parts-anchor key for a series/favorite.
pub fn parts_key_for_series(collection: &Collection, series: &bilibili::Series) -> Option<String> {
    let selected = collection.selected.as_deref();
    let video = collection
        .items
        .iter()
        .filter(|video| {
            video
                .series
                .as_ref()
                .is_some_and(|old| old.base == series.base)
        })
        .min_by_key(|video| usize::from(Some(video.id.as_str()) != selected))?;
    Some(format!("parts:v2:{}", favorite_uuid(&video.id)))
}

/// Same as `parts_key_for_series`, but prefers the active device favorite.
pub fn parts_key_for_series_lib(
    lib: &Library,
    collection: &Collection,
    series: &bilibili::Series,
) -> Result<Option<String>> {
    let active = active_favorite_legacy(lib)?;
    let selected = collection.selected.as_deref();
    let video = collection
        .items
        .iter()
        .filter(|video| {
            video
                .series
                .as_ref()
                .is_some_and(|old| old.base == series.base)
        })
        .min_by_key(|video| {
            if Some(video.id.as_str()) == selected {
                0
            } else if Some(video.id.as_str()) == active.as_deref() {
                1
            } else {
                2
            }
        });
    Ok(video.map(|video| format!("parts:v2:{}", favorite_uuid(&video.id))))
}

/// Persist the local active playback target. UI write-back and automatic play
/// compare this token instead of the current `Series.base` or selected index.
pub fn record_active(lib: &Library, favorite_id: &str, path: &Path) -> Result<()> {
    let favorite = favorite_uuid(favorite_id);
    let normalized = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let db = lib.db()?;
    let row = db
        .query_row(
            "SELECT b.part_key, b.instance_id FROM video_locations l JOIN video_favorite_parts b ON b.instance_id=l.instance_id WHERE b.favorite_id=? AND l.device_path IN (?,?) ORDER BY l.available DESC, l.verified DESC, l.updated_ms DESC LIMIT 1",
            params![favorite, path.to_string_lossy(), normalized.to_string_lossy()],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;
    let Some((part, instance)) = row else {
        return Ok(());
    };
    let part = PartKey::parse(&part)?;
    db.execute(
        "INSERT INTO video_device_state(singleton, device_id, active_favorite_id, active_part_key, active_instance_id, player_revision, updated_ms)
         SELECT 1, device_id, ?, ?, ?, 0, ? FROM cloud_sync_identity WHERE singleton=1
         ON CONFLICT(singleton) DO UPDATE SET active_favorite_id=excluded.active_favorite_id, active_part_key=excluded.active_part_key, active_instance_id=excluded.active_instance_id, player_revision=video_device_state.player_revision+1, updated_ms=excluded.updated_ms",
        params![favorite, part.as_str(), instance, now_ms()],
    )?;
    Ok(())
}

/// Subtitle/material identity for a media path once B1 has an instance row.
pub fn instance_identity_in(db: &rusqlite::Connection, path: &Path) -> Result<Option<String>> {
    Ok(instance_for_path_in(db, path)?
        .map(|instance| format!("video_subtitles_instance_{instance}")))
}

pub fn instance_identity(lib: &Library, path: &Path) -> Result<Option<String>> {
    Ok(
        instance_for_path(lib, path)?
            .map(|instance| format!("video_subtitles_instance_{instance}")),
    )
}

/// Test helper: force migration and return the graph.
pub fn force_graph(lib: &Library) -> Result<Value> {
    migrate(lib, true)?;
    graph(lib)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn part_key_roundtrip() {
        for key in [
            PartKey::Single,
            PartKey::BilibiliPart(2),
            PartKey::MediaIndex(3),
        ] {
            assert_eq!(PartKey::parse(&key.as_str()).unwrap(), key);
        }
    }
    #[test]
    fn legacy_ids_are_stable() {
        assert_eq!(favorite_uuid("abc"), favorite_uuid("abc"));
        assert_ne!(favorite_uuid("abc"), favorite_uuid("def"));
    }
}
