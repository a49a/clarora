//! Stable, portable identities for videos that can be downloaded again.
//!
//! The player still works with local paths. This module records where an online
//! video came from, derives a stable key for subtitles/progress/Q&A, and keeps a
//! small sidecar next to cached files so a re-download in another path can still
//! be re-linked to the same learning data.
use crate::{bilibili, data::Library, process};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
use url::Url;

/// Directory-level sidecar written by earlier builds. It is read-only now and is
/// only trusted for single-media directories; new writes bind to one media file.
const LEGACY_SIDECAR: &str = ".clarora-video-source.json";
const SIDECAR_VERSION: u8 = 1;
const SIDECAR_SUFFIX: &str = ".clarora-video-source.json";

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Bilibili,
    Youtube,
    Douyin,
    TikTok,
    Weibo,
    X,
}

impl Platform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bilibili => "bilibili",
            Self::Youtube => "youtube",
            Self::Douyin => "douyin",
            Self::TikTok => "tiktok",
            Self::Weibo => "weibo",
            Self::X => "x",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Bilibili => "bilibili",
            Self::Youtube => "YouTube",
            Self::Douyin => "抖音",
            Self::TikTok => "TikTok",
            Self::Weibo => "微博",
            Self::X => "X",
        }
    }

    pub fn external(self) -> Option<process::VideoSource> {
        match self {
            Self::Bilibili => None,
            Self::Youtube => Some(process::VideoSource::YouTube),
            Self::Douyin => Some(process::VideoSource::Douyin),
            Self::TikTok => Some(process::VideoSource::TikTok),
            Self::Weibo => Some(process::VideoSource::Weibo),
            Self::X => Some(process::VideoSource::X),
        }
    }

    fn from_external(source: process::VideoSource) -> Self {
        match source {
            process::VideoSource::YouTube => Self::Youtube,
            process::VideoSource::Douyin => Self::Douyin,
            process::VideoSource::TikTok => Self::TikTok,
            process::VideoSource::Weibo => Self::Weibo,
            process::VideoSource::X => Self::X,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Origin {
    pub platform: Platform,
    /// Stable video/status ID. Bilibili uses BV/av, X uses the status ID.
    pub id: String,
    /// Canonical link used for re-download.
    pub url: String,
    /// Bilibili part number or X video index. None means the source has one video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// True when the download is known to require a temporary browser/account credential.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub requires_credentials: bool,
}

#[derive(Serialize, Deserialize)]
struct Sidecar {
    version: u8,
    origin: Origin,
}

impl Origin {
    pub fn from_link(link: &process::VideoLink, requires_credentials: bool) -> Result<Self> {
        match link {
            process::VideoLink::Bilibili(url) => {
                let mut origin = Self::parse_url(url)?;
                origin.requires_credentials = requires_credentials;
                Ok(origin)
            }
            process::VideoLink::External(source, url) => {
                let mut origin = Self::parse_url(url)?;
                ensure!(
                    origin.platform == Platform::from_external(*source),
                    "视频来源与链接不一致"
                );
                origin.requires_credentials = requires_credentials;
                Ok(origin)
            }
        }
    }

    /// Build the origin for a downloaded/cached media file. A reused cache may
    /// predate this attempt, so a credential requirement already recorded for
    /// the same source is preserved instead of being downgraded.
    pub fn from_link_for_path(
        link: &process::VideoLink,
        path: &Path,
        browser_used: bool,
    ) -> Result<Self> {
        let mut origin = Self::from_link(link, false)?;
        if browser_used && origin.platform == Platform::Youtube {
            origin.requires_credentials = true;
        }
        if Self::read_sidecar(path)
            .is_some_and(|old| old.source_key() == origin.source_key() && old.requires_credentials)
        {
            origin.requires_credentials = true;
        }
        Ok(origin)
    }

    pub fn parse_url(url: &str) -> Result<Self> {
        let link = process::normalize_video_link(url)
            .with_context(|| format!("无法识别视频来源：{url}"))?;
        match link {
            process::VideoLink::Bilibili(url) => Self::bilibili(&url),
            process::VideoLink::External(source, url) => {
                Self::external(Platform::from_external(source), &url)
            }
        }
    }

    fn bilibili(url: &str) -> Result<Self> {
        let normalized = process::normalize_bilibili(url)?;
        let parsed = Url::parse(&normalized)?;
        let id = parsed
            .path()
            .trim_end_matches('/')
            .strip_prefix("/video/")
            .context("bilibili 链接缺少视频编号")?
            .to_owned();
        ensure!(
            id.starts_with("BV") || id.starts_with("av"),
            "bilibili 视频编号无效"
        );
        let part = parsed
            .query_pairs()
            .find(|(key, _)| key == "p")
            .map(|(_, value)| value.into_owned());
        Ok(Self {
            platform: Platform::Bilibili,
            id,
            url: normalized,
            part,
            requires_credentials: false,
        })
    }

    fn external(platform: Platform, url: &str) -> Result<Self> {
        let parsed = Url::parse(url)?;
        let path = parsed.path().trim_end_matches('/');
        let (id, part) = match platform {
            Platform::Youtube => {
                let id = if parsed.host_str() == Some("youtu.be") {
                    path.trim_start_matches('/')
                        .split('/')
                        .next()
                        .map(str::to_owned)
                } else if path == "/watch" {
                    parsed
                        .query_pairs()
                        .find(|(key, _)| key == "v")
                        .map(|(_, value)| value.into_owned())
                } else {
                    path.strip_prefix("/shorts/")
                        .or_else(|| path.strip_prefix("/live/"))
                        .or_else(|| path.strip_prefix("/embed/"))
                        .and_then(|value| value.split('/').next())
                        .map(str::to_owned)
                }
                .context("YouTube 链接缺少视频 ID")?;
                (id, None)
            }
            Platform::Douyin => {
                let id = path
                    .strip_prefix("/video/")
                    .or_else(|| path.strip_prefix("/share/video/"))
                    .and_then(|value| value.split('/').next())
                    .map(str::to_owned)
                    .or_else(|| {
                        parsed
                            .query_pairs()
                            .find(|(key, _)| key == "modal_id")
                            .map(|(_, value)| value.into_owned())
                    })
                    .context("抖音链接缺少视频 ID")?;
                (id, None)
            }
            Platform::TikTok => {
                let segments = path.trim_start_matches('/').split('/').collect::<Vec<_>>();
                let id = match segments.as_slice() {
                    [user, "video", id] if user.starts_with('@') => (*id).to_owned(),
                    ["video", id] | ["t", id] => (*id).to_owned(),
                    _ => anyhow::bail!("TikTok 链接缺少视频 ID"),
                };
                (id, None)
            }
            Platform::Weibo => {
                let path = path.trim_start_matches('/');
                let id = if let Some(rest) = path.strip_prefix("tv/show/") {
                    rest.replace("%3A", ":").replace("%3a", ":")
                } else {
                    path.split('/').next_back().unwrap_or_default().to_owned()
                };
                ensure!(!id.is_empty(), "微博链接缺少视频编号");
                (id, None)
            }
            Platform::X => {
                let segments = path.trim_start_matches('/').split('/').collect::<Vec<_>>();
                let (id, part) = match segments.as_slice() {
                    ["i", "web", "status", id, rest @ ..] => {
                        ((*id).to_owned(), x_video_index(rest))
                    }
                    [_, "status", id, rest @ ..] => ((*id).to_owned(), x_video_index(rest)),
                    ["statuses", id, rest @ ..] => ((*id).to_owned(), x_video_index(rest)),
                    ["i", "videos", id] | ["i", "videos", "tweet", id] => ((*id).to_owned(), None),
                    _ => anyhow::bail!("X 链接缺少帖子编号"),
                };
                (id, part)
            }
            Platform::Bilibili => anyhow::bail!("bilibili 来源不能使用外部链接"),
        };
        ensure!(valid_id(&id), "视频 ID 无效");
        Ok(Self {
            platform,
            id,
            url: url.to_owned(),
            part,
            requires_credentials: false,
        })
    }

    pub fn from_bilibili_series(series: &bilibili::Series, index: usize) -> Result<Self> {
        let part = series.parts.get(index).context("分P不存在")?;
        Self::bilibili(&series.url(index)?).map(|mut origin| {
            origin.part = Some(part.number.to_string());
            origin
        })
    }

    /// Backfill only when the cached download directory proves the source: the
    /// downloader names its directory `v2-<sha256(url)>` (older builds:
    /// `<sha256(url)>`), so a candidate URL must hash to that directory name.
    /// Filename guesses alone are never trusted, and unknown files stay local.
    pub fn from_cached_path(path: &Path) -> Option<Self> {
        let (platform, cache_key) = cache_identity(path)?;
        let stem = path.file_stem()?.to_str()?;
        let id = stem.rsplit_once(" [")?.1.strip_suffix(']')?.to_owned();
        let candidates = match platform {
            Platform::Youtube if id.len() == 11 && valid_id(&id) => {
                vec![format!("https://www.youtube.com/watch?v={id}")]
            }
            Platform::Douyin if (15..=25).contains(&id.len()) => {
                vec![format!("https://www.douyin.com/video/{id}")]
            }
            Platform::TikTok if (15..=25).contains(&id.len()) => {
                vec![format!("https://www.tiktok.com/@_/video/{id}")]
            }
            Platform::Weibo if valid_id(&id) => vec![format!("https://weibo.com/0/{id}")],
            Platform::X if id.chars().all(|c| c.is_ascii_digit()) => {
                vec![format!("https://x.com/i/web/status/{id}")]
            }
            _ => return None,
        };
        for url in candidates {
            let Ok(origin) = Self::parse_url(&url) else {
                continue;
            };
            if origin.platform == platform && sha256(&origin.url) == cache_key {
                return Some(origin);
            }
        }
        None
    }

    pub fn source_key(&self) -> String {
        if self.platform == Platform::Bilibili {
            // Keep the historical bilibili key: sha256(canonical part URL).
            return hex::encode(Sha256::digest(self.url.as_bytes()));
        }
        hex::encode(Sha256::digest(
            format!(
                "{}:{}:{}",
                self.platform.as_str(),
                self.id,
                self.part.as_deref().unwrap_or("")
            )
            .as_bytes(),
        ))
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.id.is_empty() && self.id.len() <= 256 && !self.id.chars().any(char::is_control),
            "视频来源 ID 无效"
        );
        ensure!(
            !self.url.is_empty()
                && self.url.len() <= 4096
                && !self.url.chars().any(char::is_control),
            "视频来源链接无效"
        );
        if let Some(part) = &self.part {
            ensure!(
                !part.is_empty()
                    && part.len() <= 16
                    && part
                        .chars()
                        .all(|c| c.is_ascii_digit() || c.is_ascii_alphanumeric()),
                "视频分P或序号无效"
            );
        }
        let parsed = Self::parse_url(&self.url)?;
        ensure!(
            parsed.platform == self.platform && parsed.id == self.id && parsed.part == self.part,
            "视频来源与规范化链接不一致"
        );
        Ok(())
    }

    /// Sidecar bound to this exact media file. One directory can hold several
    /// videos (restore staging, user-linked files), so the name must be unique.
    pub fn sidecar_path(path: &Path) -> Option<PathBuf> {
        let name = path.file_name()?.to_str()?;
        Some(path.with_file_name(format!(".{name}{SIDECAR_SUFFIX}")))
    }

    fn read_sidecar_file(path: &Path) -> Option<Self> {
        let raw = fs::read(path).ok()?;
        let sidecar: Sidecar = serde_json::from_slice(&raw).ok()?;
        (sidecar.version == SIDECAR_VERSION && sidecar.origin.validate().is_ok())
            .then_some(sidecar.origin)
    }

    pub fn read_sidecar(path: &Path) -> Option<Self> {
        if let Some(origin) = Self::read_sidecar_file(&Self::sidecar_path(path)?) {
            return Some(origin);
        }
        Self::read_legacy_sidecar(path)
    }

    /// An old directory-level sidecar cannot distinguish several media files in
    /// the same directory. Trust it only while that directory holds one video.
    fn read_legacy_sidecar(path: &Path) -> Option<Self> {
        // Directory-level sidecars only existed next to downloader caches.
        // Restore staging or user folders must never inherit one.
        if !playable(path) || !is_download_cache_path(path) {
            return None;
        }
        let parent = path.parent()?;
        let origin = Self::read_sidecar_file(&parent.join(LEGACY_SIDECAR))?;
        let mut media = 0_usize;
        for entry in fs::read_dir(parent).ok()?.flatten() {
            let candidate = entry.path();
            if candidate.is_file() && playable(&candidate) {
                media += 1;
                if media > 1 {
                    return None;
                }
            }
        }
        (media == 1).then_some(origin)
    }

    pub fn write_sidecar(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let parent = path.parent().context("视频路径无效")?;
        fs::create_dir_all(parent)?;
        let raw = serde_json::to_vec(&Sidecar {
            version: SIDECAR_VERSION,
            origin: self.clone(),
        })?;
        let target = Self::sidecar_path(path).context("视频路径无效")?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        std::io::Write::write_all(&mut temporary, &raw)?;
        temporary.as_file().sync_all()?;
        temporary
            .persist(&target)
            .map_err(|error| anyhow::anyhow!("无法写入视频来源文件：{}", error.error))?;
        Ok(())
    }

    pub fn unbound_source_path(&self) -> PathBuf {
        std::env::temp_dir()
            .join("clarora-video-sources")
            .join(self.source_key())
            .join("video.mp4")
    }

    pub fn restore_path(&self, lib: &Library) -> Result<PathBuf> {
        if self.platform == Platform::Bilibili {
            return bilibili::source_path(lib, &self.url);
        }
        Ok(lib
            .root
            .join("downloads")
            .join("remote-source")
            .join(self.source_key())
            .join("video.mp4"))
    }

    pub fn ensure_restore_slot(&self, lib: &Library) -> Result<PathBuf> {
        let path = self.restore_path(lib)?;
        self.write_sidecar(&path)?;
        Ok(path)
    }

    fn cache_folder(&self) -> &'static str {
        match self.platform {
            Platform::Bilibili => "remote-bilibili",
            Platform::Youtube => "remote-youtube",
            Platform::Douyin => "remote-douyin",
            Platform::TikTok => "remote-tiktok",
            Platform::Weibo => "remote-weibo",
            Platform::X => "remote-x",
        }
    }

    pub(crate) fn cached_copy(&self, lib: &Library) -> Option<PathBuf> {
        let root = lib.root.join("downloads").join(self.cache_folder());
        let mut pending = vec![(root, 0u8)];
        while let Some((directory, depth)) = pending.pop() {
            if depth > 2 {
                continue;
            }
            let Ok(entries) = fs::read_dir(&directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    pending.push((path, depth + 1));
                    continue;
                }
                if !playable(&path) {
                    continue;
                }
                if self.platform == Platform::Bilibili {
                    if media_matches_origin(&path, self) {
                        return Some(path);
                    }
                    continue;
                }
                // A cached file proves its own source when it already has a
                // sidecar. Without one, trust only the downloader cache layout:
                // the directory name is sha256 of the exact URL used, which also
                // pins the media index for X `/video/<n>` sources.
                if let Some(origin) = Self::read_sidecar(&path) {
                    if origin.source_key() == self.source_key() {
                        return Some(path);
                    }
                    continue;
                }
                if !verified_cache_file(&path, self.platform, &self.url) {
                    continue;
                }
                return Some(path);
            }
        }
        None
    }

    fn pending_path(&self, stable: &Path) -> PathBuf {
        stable.with_file_name(format!(".pending-{}.mp4", self.source_key()))
    }

    /// Write the sidecar while preserving an existing credential requirement
    /// recorded for the same source.
    fn write_sidecar_preserving(&self, path: &Path) -> Result<()> {
        let mut stored = self.clone();
        if Self::read_sidecar(path).is_some_and(|existing| {
            existing.source_key() == self.source_key() && existing.requires_credentials
        }) {
            stored.requires_credentials = true;
        }
        stored.write_sidecar(path)
    }

    pub fn pending_restore_path(&self, lib: &Library) -> Result<PathBuf> {
        Ok(self.pending_path(&self.restore_path(lib)?))
    }

    /// Reuse an existing local copy when possible; otherwise prepare a stable
    /// source slot with a sidecar so learning data can be re-linked.
    pub fn resolve_restore_path(&self, lib: &Library) -> Result<PathBuf> {
        if let Some(path) = self.cached_copy(lib) {
            self.write_sidecar_preserving(&path)?;
            return Ok(path);
        }
        let stable = self.restore_path(lib)?;
        if playable(&stable) {
            if media_matches_origin(&stable, self) {
                return Ok(stable);
            }
            // Existing slot files are never trusted by content alone. Keep the
            // stale file untouched and hand the caller a pending slot that
            // carries the right source identity; the next download replaces it.
            let pending = self.pending_path(&stable);
            if playable(&pending) {
                if media_matches_origin(&pending, self) {
                    return Ok(pending);
                }
                // Leave a foreign non-empty pending file untouched; the caller
                // must redownload into a trustworthy slot.
                return Ok(pending);
            }
            self.write_sidecar(&pending)?;
            return Ok(pending);
        }
        let collection = crate::video_library::Collection::load(lib).ok();
        if let Some(collection) = collection {
            for video in &collection.items {
                for candidate in video
                    .series
                    .as_ref()
                    .map(|series| {
                        series
                            .parts
                            .iter()
                            .enumerate()
                            .filter_map(|(index, part)| {
                                let path = part.path.clone()?;
                                Some((path, index))
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
                {
                    let (path, index) = candidate;
                    if let Some(series) = &video.series
                        && let Ok(origin) = Self::from_bilibili_series(series, index)
                        && origin.source_key() == self.source_key()
                        && playable(&path)
                        && media_matches_origin(&path, self)
                    {
                        self.write_sidecar_preserving(&path)?;
                        return Ok(path);
                    }
                }
                let candidate = video
                    .origin
                    .clone()
                    .or_else(|| Self::from_cached_path(&video.path));
                if let Some(origin) = candidate
                    && origin.source_key() == self.source_key()
                    && let Some(path) = video.playable_path()
                    && media_matches_origin(&path, self)
                {
                    self.write_sidecar_preserving(&path)?;
                    return Ok(path);
                }
            }
        }
        self.ensure_restore_slot(lib)
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'))
}

fn is_hex64(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn sha256(value: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(value.as_bytes()))
}

fn is_download_cache_path(path: &Path) -> bool {
    path.ancestors()
        .take(5)
        .any(|ancestor| ancestor.file_name().is_some_and(|name| name == "downloads"))
}

/// The downloader names its directory `[v2-]<sha256(url)>` (and marks a
/// finished v2 directory with a `completed` file). Both are required here.
fn verified_cache_file(path: &Path, platform: Platform, url: &str) -> bool {
    let Some((cached_platform, key)) = cache_identity(path) else {
        return false;
    };
    if cached_platform != platform || key != sha256(url) {
        return false;
    }
    let Some(directory) = path.parent() else {
        return false;
    };
    let name = directory
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if name.starts_with("v2-") && !directory.join("completed").is_file() {
        return false;
    }
    true
}

/// Downloader cache layout: `downloads/<platform-folder>/[v2-]<sha256(url)>/`.
/// The directory name is the only trusted provenance for pre-sidecar downloads.
fn cache_identity(path: &Path) -> Option<(Platform, String)> {
    let file_dir = path.parent()?;
    let name = file_dir.file_name()?.to_str()?;
    let key = name.strip_prefix("v2-").unwrap_or(name);
    if !is_hex64(key) {
        return None;
    }
    let platform = match file_dir.parent()?.file_name()?.to_str()? {
        "remote-youtube" => Platform::Youtube,
        "remote-douyin" => Platform::Douyin,
        "remote-tiktok" => Platform::TikTok,
        "remote-weibo" => Platform::Weibo,
        "remote-x" => Platform::X,
        _ => return None,
    };
    if file_dir.parent()?.parent()?.file_name()?.to_str()? != "downloads" {
        return None;
    }
    Some((platform, key.to_owned()))
}

fn playable(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["mp4", "m4v", "mkv", "mov", "webm", "avi"]
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
        && path.is_file()
        && fs::metadata(path).is_ok_and(|meta| meta.len() > 0)
}

fn x_video_index(rest: &[&str]) -> Option<String> {
    match rest {
        ["video", index] if index.chars().all(|c| c.is_ascii_digit()) => Some((*index).to_owned()),
        _ => None,
    }
}

/// Stable identity for video-bound learning data. The sidecar/path key wins so
/// re-downloading a file with a different name or digest keeps the same data.
pub fn identity_key(path: &Path) -> Option<String> {
    if let Some(origin) = Origin::read_sidecar(path) {
        return Some(origin.source_key());
    }
    if let Some(key) = bilibili::source_identity(path) {
        return Some(key);
    }
    if path.file_name()?.to_str()? != "video.mp4" {
        return None;
    }
    let parent = path.parent()?;
    let key = parent.file_name()?.to_str()?;
    if key.len() != 64
        || !key.bytes().all(|b| b.is_ascii_hexdigit())
        || parent.parent()?.file_name()?.to_str()? != "remote-source"
        || parent.parent()?.parent()?.file_name()?.to_str()? != "downloads"
    {
        return None;
    }
    Some(key.to_owned())
}

pub fn qa_identity(path: &Path) -> Option<String> {
    let key = identity_key(path)?;
    match Origin::read_sidecar(path) {
        Some(origin) if origin.platform == Platform::Bilibili => Some(format!("bilibili:{key}")),
        Some(_) => Some(format!("source:{key}")),
        None if bilibili::source_identity(path).is_some() => Some(format!("bilibili:{key}")),
        None => Some(format!("source:{key}")),
    }
}

/// True when the media itself proves the expected source: an identity sidecar,
/// the bilibili cache layout, or a verified downloader cache entry. A plain
/// non-empty file at a stable slot does not count.
pub fn media_matches_origin(path: &Path, origin: &Origin) -> bool {
    if let Some(existing) = Origin::read_sidecar(path) {
        return existing.source_key() == origin.source_key();
    }
    if origin.platform == Platform::Bilibili {
        // Bilibili cache paths are predictable, so path shape alone is only a
        // locator; an existing byte needs an identity sidecar.
        return Origin::read_sidecar(path)
            .is_some_and(|existing| existing.source_key() == origin.source_key());
    }
    verified_cache_file(path, origin.platform, &origin.url)
}

/// Write the sidecar beside a downloaded/restored file without failing the
/// user-visible operation when a cache directory is read-only.
pub fn stamp_path(path: &Path, origin: &Origin) {
    let mut stored = origin.clone();
    // Never downgrade a known credential requirement while stamping/reusing.
    if Origin::read_sidecar(path).is_some_and(|existing| {
        existing.source_key() == origin.source_key() && existing.requires_credentials
    }) {
        stored.requires_credentials = true;
    }
    let _ = stored.write_sidecar(path);
}

fn is_pending_slot(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with(".pending-"))
}

fn is_stale_canonical_slot(lib: &Library, path: &Path, origin: &Origin) -> bool {
    if !path.is_file() || media_matches_origin(path, origin) {
        return false;
    }
    is_pending_slot(path)
        || origin.restore_path(lib).is_ok_and(|stable| {
            stable.canonicalize().unwrap_or(stable)
                == path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
        })
}

/// Stamp restored/imported media, but never launder a pre-existing unverified
/// file at the source's canonical slot.
pub fn stamp_library(videos: &crate::video_library::Collection, lib: &Library) {
    for video in &videos.items {
        if let Some(origin) = &video.origin
            && !is_stale_canonical_slot(lib, &video.path, origin)
        {
            stamp_path(&video.path, origin);
        }
        if let Some(series) = &video.series {
            stamp_series(series, lib);
        }
    }
}

/// Snapshot sidecar files for a set of media paths so a failed transaction can
/// restore exactly what existed before stamping.
pub fn sidecar_backup(paths: &[PathBuf]) -> Result<Vec<(PathBuf, Option<Vec<u8>>)>> {
    let mut seen = std::collections::BTreeSet::new();
    let mut entries = Vec::new();
    for path in paths {
        let Some(sidecar) = Origin::sidecar_path(path) else {
            continue;
        };
        if !seen.insert(sidecar.clone()) {
            continue;
        }
        match std::fs::read(&sidecar) {
            Ok(bytes) => entries.push((sidecar, Some(bytes))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                entries.push((sidecar, None));
            }
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("无法读取来源旁车：{}", sidecar.display()));
            }
        }
    }
    Ok(entries)
}

pub fn sidecar_restore(entries: Vec<(PathBuf, Option<Vec<u8>>)>) {
    for (sidecar, bytes) in entries {
        match bytes {
            Some(bytes) => {
                if let Some(parent) = sidecar.parent()
                    && std::fs::create_dir_all(parent).is_ok()
                {
                    let _ = std::fs::write(&sidecar, bytes);
                }
            }
            None => {
                let _ = std::fs::remove_file(&sidecar);
            }
        }
    }
}

pub fn stamp_series(series: &bilibili::Series, lib: &Library) {
    for (index, part) in series.parts.iter().enumerate() {
        if let (Some(path), Ok(origin)) = (
            part.path.as_ref(),
            Origin::from_bilibili_series(series, index),
        ) && !is_stale_canonical_slot(lib, path, &origin)
        {
            stamp_path(path, &origin);
        }
    }
}
