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

mod migration;
mod queries;
pub(crate) use migration::sync_in;
use migration::*;
pub use migration::{ensure_migrated, migrate};
use queries::*;
pub use queries::{
    TargetToken, ensure_target_slot, force_graph, graph, has_legacy_migration, install_download,
    install_download_at, instance_for_path, instance_for_path_in, instance_identity,
    instance_identity_in, parts_key_for_series, parts_key_for_series_lib, progress_key_for_path,
    progress_key_for_video, projection, record_active, target_for_path, target_is_current,
    target_token,
};
pub(crate) use queries::{mark_location_missing, referenced_locations, target_token_in};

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
