//! Portable manifest schema, attachment references, and snapshot capture.
use super::{MediaPolicy, check_cancel};
use crate::data::{
    Library, Row, id,
    schema::{OPTIONAL_TABLES, PREFERENCES, TABLES},
    text,
};
use crate::process::Cancel;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u32,
    pub id: String,
    #[serde(rename = "createdAt")]
    pub created_at: String,
    pub data: BTreeMap<String, Vec<Row>>,
    pub files: BTreeMap<String, String>,
    /// Re-downloadable Bilibili originals; never object-storage file keys.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sources: BTreeMap<String, String>,
    /// Sidecar evidence per file/source reference, stored as a ZIP entry name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sidecars: BTreeMap<String, String>,
    /// Authoritative origin evidence captured by source key. Restore may write
    /// sidecars from this map when the archive did not carry one.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub origins: BTreeMap<String, crate::video_source::Origin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<LibraryState>,
}
/// Optional v2 extension. Old GPUI/RN backups omit this section entirely.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LibraryState {
    pub videos: Option<crate::video_library::Collection>,
    pub books: Vec<BookAttachment>,
    pub subtitles: Vec<SubtitleAttachment>,
    pub contexts: Vec<ContextBinding>,
    pub settings: BTreeMap<String, String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BookAttachment {
    pub path: String,
    pub name: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubtitleAttachment {
    pub video: String,
    pub subtitle: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextBinding {
    pub context: String,
    pub page: String,
    pub path: String,
    /// Typed media instance captured with the backup context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    /// None = ordinary material path, -1 = all video subtitles, >=0 = subtitle index.
    pub cue: Option<i64>,
}
pub(super) fn hash(value: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(value.as_bytes()))
}
pub(super) fn material_context(page: &str, material: &str) -> String {
    hash(&format!("{page}:{material}"))
}
fn hash_id(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|c| c.is_ascii_hexdigit())
}
pub(super) fn safe_setting(key: &str) -> bool {
    PREFERENCES.contains(&key)
        || key.strip_prefix("reader_progress_").is_some_and(hash_id)
        || key.strip_prefix("chat_draft_").is_some_and(hash_id)
        || key.strip_prefix("key_points_").is_some_and(|id| {
            !id.is_empty()
                && id.len() <= 128
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
        })
}
/// Revision sync keeps its historical payload: local playback progress is a
/// per-device setting and must not travel through the shared sync view.
pub(crate) fn safe_setting_sync(key: &str) -> bool {
    (PREFERENCES.contains(&key) && !crate::data::schema::SYNC_EXCLUDED_PREFERENCES.contains(&key))
        || key.strip_prefix("reader_progress_").is_some_and(hash_id)
        || key.strip_prefix("chat_draft_").is_some_and(hash_id)
        || key.strip_prefix("key_points_").is_some_and(|id| {
            !id.is_empty()
                && id.len() <= 128
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
        })
}
fn valid_book_name(name: &str) -> bool {
    let path = Path::new(name);
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|s| matches!(s, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"));
    !name.is_empty()
        && name.len() <= 255
        && !reserved
        && !name.starts_with('.')
        && !name.ends_with([' ', '.'])
        && !name
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        && path.file_name().and_then(|s| s.to_str()) == Some(name)
        && crate::ebook::supported(path)
}
impl LibraryState {
    pub(super) fn map_paths(&mut self, map: &mut impl FnMut(&str) -> Result<String>) -> Result<()> {
        if let Some(collection) = &mut self.videos {
            for video in &mut collection.items {
                video.path = PathBuf::from(map(&video.path.to_string_lossy())?);
                if let Some(series) = &mut video.series {
                    for part in &mut series.parts {
                        if let Some(path) = &mut part.path {
                            *path = PathBuf::from(map(&path.to_string_lossy())?);
                        }
                    }
                }
            }
        }
        for book in &mut self.books {
            book.path = map(&book.path)?;
        }
        for subtitle in &mut self.subtitles {
            subtitle.video = map(&subtitle.video)?;
            subtitle.subtitle = map(&subtitle.subtitle)?;
        }
        for binding in &mut self.contexts {
            binding.path = map(&binding.path)?;
        }
        for key in ["last_video_position", "pdf_current"] {
            if let Some(value) = self.settings.get_mut(key) {
                let mut object: Value =
                    serde_json::from_str(value).context("备份阅读/播放位置损坏")?;
                if let Some(path) = object["path"].as_str().filter(|s| !s.is_empty()) {
                    object["path"] = json!(map(path)?);
                }
                *value = object.to_string();
            }
        }
        if let Some(value) = self.settings.get_mut("video_progress_v1") {
            let mut state: Value = serde_json::from_str(value).context("备份视频进度损坏")?;
            if let Some(recent) = state.get_mut("recent")
                && let Some(key) = recent.as_str().filter(|key| key.starts_with("f:"))
            {
                *recent = json!(format!("f:{}", map(&key[2..])?));
            }
            if let Some(items) = state.get_mut("items").and_then(Value::as_object_mut) {
                let mut remapped = serde_json::Map::new();
                for (key, item) in std::mem::take(items) {
                    let key = if let Some(path) = key.strip_prefix("f:") {
                        format!("f:{}", map(path)?)
                    } else {
                        key
                    };
                    remapped.insert(key, item);
                }
                *items = remapped;
            }
            *value = state.to_string();
        }
        Ok(())
    }
}
fn library_state(
    lib: &Library,
    data: &BTreeMap<String, Vec<Row>>,
    settings: &BTreeMap<String, String>,
    cancel: &Cancel,
    sync: bool,
) -> Result<LibraryState> {
    let mut state = LibraryState::default();
    if let Some(videos) = crate::video_library::Collection::from_settings(settings)? {
        state.videos = Some(videos);
    } else if let Some(value) = settings.get("recent_videos").filter(|s| !s.is_empty()) {
        let paths: Vec<PathBuf> = serde_json::from_str(value)?;
        if !paths.is_empty() {
            let series = settings
                .get("bilibili_series")
                .filter(|s| !s.is_empty())
                .map(|s| serde_json::from_str::<crate::bilibili::Series>(s))
                .transpose()?;
            let mut videos = crate::video_library::Collection::default();
            let ids = videos.add(&paths, series.as_ref())?;
            videos.selected = ids.first().cloned();
            state.videos = Some(videos);
        }
    }
    let mut paths = std::collections::BTreeSet::new();
    for entry in fs::read_dir(lib.root.join("pdf"))? {
        check_cancel(cancel)?;
        let path = entry?.path();
        if path.is_file() && crate::ebook::supported(&path) {
            paths.insert(path);
        }
    }
    if let Some(current) = settings.get("pdf_current").filter(|s| !s.is_empty()) {
        let current: Value = serde_json::from_str(current).context("当前阅读位置损坏，未备份")?;
        if let Some(path) = current["path"].as_str().filter(|s| !s.is_empty()) {
            let path = PathBuf::from(path);
            ensure!(crate::ebook::supported(&path), "当前阅读文件格式无效");
            paths.insert(path);
        }
    }
    for path in paths {
        ensure!(
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(valid_book_name),
            "书库文件名不兼容，请重命名后备份：{}",
            path.display()
        );
        state.books.push(BookAttachment {
            name: path
                .file_name()
                .context("书籍名称无效")?
                .to_string_lossy()
                .into_owned(),
            path: path.to_string_lossy().into_owned(),
        });
    }
    // Only explicitly named UI/learning settings cross the backup boundary.
    state.settings = settings
        .iter()
        .filter(|(key, value)| {
            let allowed = if sync {
                safe_setting_sync(key)
            } else {
                safe_setting(key)
            };
            allowed && !key.starts_with("chat_draft_") && !value.is_empty()
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mut contexts = std::collections::BTreeSet::new();
    for row in data
        .get("ai_records")
        .into_iter()
        .flatten()
        .filter(|row| text(row, "kind") == "chat")
    {
        if let Ok(payload) = serde_json::from_str::<Value>(&text(row, "payload"))
            && let Some(context) = payload["context"].as_str()
        {
            contexts.insert(context.to_string());
        }
    }
    for key in settings.keys() {
        if let Some(context) = key.strip_prefix("chat_draft_").filter(|s| hash_id(s)) {
            contexts.insert(context.to_string());
        }
    }
    let mut add = |page: &str, path: &Path, cue: Option<i64>, material: &str| {
        let context = material_context(page, material);
        if contexts.contains(&context) {
            let instance_id = if page == "video" {
                crate::video_model::instance_for_path(lib, path)
                    .ok()
                    .flatten()
            } else {
                None
            };
            state.contexts.push(ContextBinding {
                context,
                page: page.into(),
                path: path.to_string_lossy().into_owned(),
                instance_id,
                cue,
            });
        }
    };
    for book in &state.books {
        add("pdf", Path::new(&book.path), None, &book.path);
    }
    let mut video_paths = std::collections::BTreeSet::new();
    if let Some(videos) = &state.videos {
        for video in &videos.items {
            video_paths.insert(video.path.clone());
            if let Some(series) = &video.series {
                for part in &series.parts {
                    if let Some(path) = &part.path {
                        video_paths.insert(path.clone());
                    }
                }
            }
        }
    }
    for video in video_paths {
        check_cancel(cancel)?;
        add("video", &video, None, &video.to_string_lossy());
        let Some(subtitle) = crate::video_subtitles::setting_for(lib, &video)? else {
            continue;
        };
        if !subtitle.is_empty() {
            let path = PathBuf::from(&subtitle);
            ensure!(path.starts_with(lib.root.join("media")), "字幕缓存路径无效");
            let cues = crate::subtitles::parse(
                &fs::read_to_string(&path).context("视频字幕缓存缺失，未备份")?,
            );
            state.subtitles.push(SubtitleAttachment {
                video: video.to_string_lossy().into_owned(),
                subtitle: subtitle.clone(),
            });
            if !contexts.is_empty()
                && let Ok(material) = crate::video_qa::build_for_backup(
                    lib,
                    &video,
                    &cues,
                    crate::video_qa::Scope::All,
                    0.,
                    "",
                )
            {
                add("video", &video, Some(-1), &material.key);
            }
            for index in 0..if contexts.is_empty() { 0 } else { cues.len() } {
                check_cancel(cancel)?;
                if let Ok(material) = crate::video_qa::build_for_backup(
                    lib,
                    &video,
                    &cues,
                    crate::video_qa::Scope::Cue(index),
                    0.,
                    "",
                ) {
                    add("video", &video, Some(index as i64), &material.key);
                }
            }
        }
    }
    // Preserve drafts for known stable contexts and reconstructible path contexts.
    for (key, value) in settings {
        if key.starts_with("chat_draft_") && safe_setting(key) && !value.is_empty() {
            state.settings.insert(key.clone(), value.clone());
        }
    }
    Ok(state)
}
pub(super) fn map_manifest(
    manifest: &mut Manifest,
    mut map: impl FnMut(&str) -> Result<String>,
) -> Result<()> {
    let mut mapped = HashMap::new();
    {
        let mut remember = |path: &str| -> Result<String> {
            let target = map(path)?;
            mapped.insert(path.to_string(), target.clone());
            Ok(target)
        };
        map_media(&mut manifest.data, &mut remember)?;
        if let Some(library) = &mut manifest.library {
            library.map_paths(&mut remember)?;
        }
    }
    crate::clip_marks::map_sources(&mut manifest.data, &mapped)?;
    Ok(())
}
pub(super) fn map_media(
    data: &mut BTreeMap<String, Vec<Row>>,
    mut map: impl FnMut(&str) -> Result<String>,
) -> Result<()> {
    for spec in TABLES.iter().filter(|spec| !spec.media.is_empty()) {
        if let Some(rows) = data.get_mut(spec.name) {
            for row in rows {
                for field in spec.media {
                    let uri = text(row, field);
                    if !uri.is_empty() {
                        row.insert((*field).into(), json!(map(&uri)?));
                    }
                }
            }
        }
    }
    if let Some(rows) = data.get_mut("discover_favorites") {
        for row in rows {
            let mut payload: Value = serde_json::from_str(&text(row, "payload"))?;
            if let Some(uri) = payload["audio"]["uri"].as_str() {
                let mapped = map(uri)?;
                payload["audio"]["uri"] = json!(mapped);
                row.insert("payload".into(), json!(payload.to_string()));
            }
        }
    }
    if let Some(rows) = data.get_mut("ai_records") {
        for row in rows
            .iter_mut()
            .filter(|row| text(row, "kind") == "speaking_question")
        {
            let mut payload: Value = serde_json::from_str(&text(row, "payload"))?;
            if let Some(path) = payload["audio"]["path"].as_str() {
                payload["audio"]["path"] = json!(map(path)?);
            }
            row.insert("payload".into(), json!(payload.to_string()));
        }
    }
    if let Some(rows) = data.get_mut("focus_notes") {
        for row in rows {
            let images = crate::focus_notes::images_for_map(row)?;
            let mut mapped = Vec::with_capacity(images.len());
            for image in images {
                mapped.push(map(&image)?);
            }
            crate::focus_notes::set_images(row, &mapped)?;
        }
    }
    Ok(())
}
pub fn collect(lib: &Library) -> Result<(Manifest, BTreeMap<String, PathBuf>)> {
    collect_cancellable(lib, &crate::process::cancel_token(), MediaPolicy::Full)
}
pub(super) fn source_origins(
    state: &LibraryState,
) -> Result<BTreeMap<PathBuf, (crate::video_source::Origin, bool)>> {
    let mut sources = BTreeMap::new();
    if let Some(videos) = &state.videos {
        for video in &videos.items {
            let keep_local = video.keep_local;
            if let Some(series) = &video.series {
                for (index, part) in series.parts.iter().enumerate() {
                    if let Some(path) = &part.path
                        && let Ok(origin) =
                            crate::video_source::Origin::from_bilibili_series(series, index)
                    {
                        sources.insert(path.clone(), (origin, keep_local));
                    }
                }
                let index = series
                    .parts
                    .iter()
                    .position(|p| p.path.as_ref() == Some(&video.path))
                    .or_else(|| (series.parts.len() > 1).then_some(0));
                if let Some(index) = index
                    && let Ok(origin) =
                        crate::video_source::Origin::from_bilibili_series(series, index)
                {
                    sources.insert(video.path.clone(), (origin, keep_local));
                }
            } else if let Some(origin) = &video.origin {
                sources.insert(video.path.clone(), (origin.clone(), keep_local));
            }
        }
    }
    Ok(sources)
}
pub(super) fn source_paths(state: &LibraryState) -> Result<BTreeMap<PathBuf, String>> {
    Ok(source_origins(state)?
        .into_iter()
        .map(|(path, (origin, _))| (path, origin.url))
        .collect())
}
fn remap_library_paths(
    library: &mut LibraryState,
    data: &mut BTreeMap<String, Vec<Row>>,
    strings: &BTreeMap<String, String>,
) -> Result<()> {
    if strings.is_empty() {
        return Ok(());
    }
    for subtitle in &mut library.subtitles {
        if let Some(new) = strings.get(&subtitle.video) {
            subtitle.video = new.clone();
        }
    }
    for binding in &mut library.contexts {
        if let Some(new) = strings.get(&binding.path) {
            binding.path = new.clone();
        }
    }
    if let Some(value) = library.settings.get_mut("last_video_position")
        && let Ok(mut position) = serde_json::from_str::<Value>(value)
        && let Some(path) = position["path"].as_str()
        && let Some(new) = strings.get(path)
    {
        position["path"] = json!(new);
        *value = position.to_string();
    }
    map_media(data, |uri| {
        Ok(strings.get(uri).cloned().unwrap_or_else(|| uri.into()))
    })?;
    let clip_strings: HashMap<String, String> = strings
        .iter()
        .map(|(old, new)| (old.clone(), new.clone()))
        .collect();
    crate::clip_marks::map_sources(data, &clip_strings)?;
    Ok(())
}

pub(super) fn collect_cancellable(
    lib: &Library,
    cancel: &Cancel,
    policy: MediaPolicy,
) -> Result<(Manifest, BTreeMap<String, PathBuf>)> {
    check_cancel(cancel)?;
    // Portable backups backfill source metadata before taking the snapshot.
    // Revision sync keeps its existing path-based behavior and fingerprint.
    let loaded_videos = if policy != MediaPolicy::SyncLegacy {
        Some(crate::video_library::Collection::load_read_only(lib)?)
    } else {
        None
    };
    let (data, settings) = lib.vault_with_settings()?;
    let released = crate::local_cache::records(
        settings
            .get(crate::local_cache::RELEASED_KEY)
            .map_or("", String::as_str),
    )?;
    let sync = policy == MediaPolicy::SyncLegacy;
    let manually_deleted = if sync {
        crate::local_cache::deleted_records(
            settings
                .get(crate::local_cache::DELETED_KEY)
                .map_or("", String::as_str),
        )?
    } else {
        Default::default()
    };
    let mut library = library_state(lib, &data, &settings, cancel, sync)?;
    if let Some(videos) = loaded_videos {
        library.videos = Some(videos);
    }
    // Merge duplicate favorites on real paths before media references hide them,
    // and move dependent learning data along with the surviving favorite.
    let mut data = data;
    crate::focus_periods::seal_open_for_snapshot(&mut data);
    if let Some(videos) = &mut library.videos {
        let (_, paths) = videos.merge_duplicate_sources_in_memory();
        remap_library_paths(&mut library, &mut data, &paths)?;
    }
    let mut origins = BTreeMap::new();
    if let Some(videos) = &library.videos {
        for video in &videos.items {
            if let Some(origin) = &video.origin {
                origins.insert(origin.source_key(), origin.clone());
            }
            if let Some(series) = &video.series {
                for index in 0..series.parts.len() {
                    if let Ok(origin) =
                        crate::video_source::Origin::from_bilibili_series(series, index)
                    {
                        origins.insert(origin.source_key(), origin);
                    }
                }
            }
        }
    }
    let mut source_origins = source_origins(&library)?;
    for (path, origin) in source_origins.clone() {
        if let Ok(path) = path.canonicalize() {
            source_origins.insert(path, origin);
        }
    }
    let mut manifest = Manifest {
        version: 2,
        id: id(),
        created_at: chrono::Utc::now().to_rfc3339(),
        data,
        files: BTreeMap::new(),
        sources: BTreeMap::new(),
        sidecars: BTreeMap::new(),
        origins,
        library: Some(library),
    };
    crate::focus_notes::absolutize_images(&mut manifest.data, &lib.root)?;
    let mut paths = BTreeMap::new();
    let mut refs: HashMap<PathBuf, String> = HashMap::new();
    let mut sources = BTreeMap::new();
    map_manifest(&mut manifest, |uri| {
        check_cancel(cancel)?;
        let original = local_path(uri)?;
        ensure!(
            !sync || !crate::local_cache::is_manually_missing(&original, &manually_deleted),
            "本机文件已删除。请恢复文件或移除对应记录后再同步，以保留其他设备的媒体引用"
        );
        let released_missing =
            !original.is_file() && released.iter().any(|entry| entry.is_path(&original));
        let origin = source_origins.get(&original).or_else(|| {
            original
                .canonicalize()
                .ok()
                .as_ref()
                .and_then(|p| source_origins.get(p))
        });
        let untrusted_existing = origin.is_some_and(|(origin, _)| {
            original.is_file() && !crate::video_source::media_matches_origin(&original, origin)
        });
        // A protected/local file without verified source evidence is still the
        // user's only copy. Attach its bytes instead of treating it as a
        // re-downloadable source; missing files are rejected below.
        let linkable = origin.is_some_and(|(origin, keep_local)| {
            // Existing bytes that do not prove their source are never attached:
            // another device must download them through the verified pipeline.
            if untrusted_existing {
                // Keep a protected original's bytes; a replaceable, non-protected
                // cache remains a source link. Credential-protected unknowns are
                // attached rather than downgraded to an anonymous link.
                return !origin.requires_credentials && !*keep_local;
            }
            match policy {
                MediaPolicy::Light => !origin.requires_credentials && !*keep_local,
                MediaPolicy::Full => {
                    !original.is_file() && !origin.requires_credentials && !*keep_local
                }
                // Revision sync keeps the bilibili link policy, but a missing file
                // (for example after restoring a light backup) still needs a source
                // reference instead of failing the whole sync capture.
                MediaPolicy::SyncLegacy => {
                    (origin.platform == crate::video_source::Platform::Bilibili && !*keep_local)
                        || !original.is_file()
                }
            }
        });
        if let Some((origin, _)) =
            origin.filter(|_| linkable && (!released_missing || policy != MediaPolicy::Full))
        {
            let reference = format!("source:{}", origin.source_key());
            sources.insert(reference.clone(), origin.url.clone());
            return Ok(reference);
        }
        ensure!(
            !released_missing,
            "请先在「本地音视频存储」恢复已释放的媒体，再继续备份或同步"
        );
        let path = original.canonicalize().with_context(|| {
            format!(
                "备份附件缺失：{}",
                Path::new(uri)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
            )
        })?;
        if let Some(reference) = refs.get(&path) {
            return Ok(reference.clone());
        }
        ensure!(path.is_file(), "备份附件不是文件");
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("bin");
        ensure!(valid_extension(ext), "备份附件扩展名无效");
        let reference = format!("media:{}", paths.len());
        paths.insert(reference.clone(), path.clone());
        refs.insert(path, reference.clone());
        Ok(reference)
    })?;
    manifest.sources = sources;
    Ok((manifest, paths))
}
fn local_path(uri: &str) -> Result<PathBuf> {
    if uri.starts_with("file:") {
        url::Url::parse(uri)?
            .to_file_path()
            .map_err(|_| anyhow::anyhow!("附件路径无效"))
    } else {
        Ok(PathBuf::from(uri))
    }
}
pub(super) fn valid_extension(ext: &str) -> bool {
    !ext.is_empty() && ext.len() <= 15 && ext.bytes().all(|c| c.is_ascii_alphanumeric())
}
pub fn validate(manifest: &mut Manifest) -> Result<()> {
    ensure!(
        matches!(manifest.version, 2 | 3)
            && manifest.id.len() <= 128
            && regex::Regex::new(r"^[a-z0-9-]+$")?.is_match(&manifest.id),
        "备份版本或标识错误"
    );
    manifest.data.entry("sentence_cards".into()).or_default();
    for table in OPTIONAL_TABLES {
        manifest.data.entry((*table).into()).or_default();
    }
    for spec in TABLES {
        let table = spec.name;
        let columns = spec.columns;
        let rows = manifest.data.get_mut(table).context("缺少备份数据表")?;
        ensure!(rows.len() <= 500000, "数据表过大");
        for row in rows {
            // Backups created before practice-group notes existed do not have
            // this column. Default it instead of rejecting an otherwise valid
            // old backup.
            if (table == "listening_practices" || table == "listening_audios")
                && !row.get("note").is_some_and(|value| value.is_string())
            {
                row.insert("note".into(), json!(""));
            }
            if table == "focus_notes" && !row.get("images").is_some_and(|value| value.is_string()) {
                row.insert("images".into(), json!("[]"));
            }
            ensure!(
                columns.iter().all(|col| row
                    .get(*col)
                    .is_some_and(|v| v.is_string() || v.is_number() || v.is_null())),
                "备份字段无效：{table}"
            );
        }
    }
    if let Some(library) = &manifest.library {
        ensure!(
            library.books.len() <= 10000
                && library.subtitles.len() <= 10000
                && library.contexts.len() <= 100000
                && library.settings.len() <= 500000,
            "备份书库或设置过大"
        );
        for (key, value) in &library.settings {
            ensure!(
                safe_setting(key) && value.len() <= 4 * 1024 * 1024,
                "备份包含不允许的设置：{key}"
            );
        }
        for book in &library.books {
            ensure!(valid_book_name(&book.name), "备份书籍名称无效");
        }
        for binding in &library.contexts {
            ensure!(
                hash_id(&binding.context)
                    && ["pdf", "video"].contains(&binding.page.as_str())
                    && (binding.page == "video" || binding.cue.is_none())
                    && binding.cue.is_none_or(|i| (-1..10000).contains(&i)),
                "备份材料会话无效"
            );
        }
    }
    ensure!(manifest.sources.len() <= 100000, "备份视频来源过多");
    let mut used = std::collections::BTreeSet::new();
    for (reference, url) in &manifest.sources {
        let origin = crate::video_source::Origin::parse_url(url)
            .with_context(|| format!("备份视频来源无效：{url}"))?;
        ensure!(
            reference == &format!("source:{}", origin.source_key()),
            "备份视频来源标识无效"
        );
    }
    if let Some(videos) = manifest.library.as_ref().and_then(|s| s.videos.as_ref()) {
        let mut check_source = |path: &Path, origin: &crate::video_source::Origin| -> Result<()> {
            let reference = path.to_string_lossy();
            if reference.starts_with("source:") {
                // Different canonical URL variants (for example a TikTok URL
                // with or without the username) share one stable source key.
                // Restoring through any of them reaches the same media.
                ensure!(
                    reference == format!("source:{}", origin.source_key())
                        && manifest
                            .sources
                            .get(reference.as_ref())
                            .is_some_and(|stored| {
                                crate::video_source::Origin::parse_url(stored)
                                    .is_ok_and(|stored| stored.source_key() == origin.source_key())
                            }),
                    "视频来源与分P不匹配"
                );
                used.insert(reference.into_owned());
            }
            Ok(())
        };
        for video in &videos.items {
            if let Some(series) = &video.series {
                for (index, part) in series.parts.iter().enumerate() {
                    if let Some(path) = &part.path
                        && let Ok(origin) =
                            crate::video_source::Origin::from_bilibili_series(series, index)
                    {
                        check_source(path, &origin)?;
                    }
                }
                let index = series
                    .parts
                    .iter()
                    .position(|p| p.path.as_ref() == Some(&video.path))
                    .or(series.current)
                    .unwrap_or(series.requested);
                let origin = crate::video_source::Origin::from_bilibili_series(series, index)?;
                check_source(&video.path, &origin)?;
            } else if let Some(origin) = &video.origin {
                check_source(&video.path, origin)?;
            } else {
                ensure!(
                    !video.path.to_string_lossy().starts_with("source:"),
                    "本地视频不能引用网络来源"
                );
            }
        }
    }
    ensure!(
        used.len() == manifest.sources.len(),
        "备份包含未绑定视频的来源链接"
    );
    let references = regex::Regex::new(r"^media:[0-9]+$")?;
    let files = &manifest.files;
    let mut check = manifest.clone();
    map_manifest(&mut check, |reference| {
        if let Some(url) = manifest.sources.get(reference) {
            return Ok(crate::video_source::Origin::parse_url(url)?
                .unbound_source_path()
                .to_string_lossy()
                .into_owned());
        }
        ensure!(
            references.is_match(reference) && files.contains_key(reference),
            "备份缺少或包含无效附件引用"
        );
        Ok(std::env::temp_dir()
            .join(reference.replace(':', "-"))
            .to_string_lossy()
            .into_owned())
    })?;
    if let Some(videos) = check.library.as_ref().and_then(|s| s.videos.as_ref()) {
        videos.validate()?;
    }
    Ok(())
}
