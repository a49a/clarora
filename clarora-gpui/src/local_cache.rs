//! Release only app-managed media with a verified, restorable cloud attachment.
use crate::{
    backup::{Storage, cloud},
    data::{Library, Row, text},
    object_storage::check_cancel,
    process::Cancel,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub(crate) const RELEASED_KEY: &str = "released_local_media_v1";
pub(crate) const DELETED_KEY: &str = "deleted_local_media_v1";

#[derive(Clone)]
pub enum DeleteTarget {
    Audio(String),
    Video(String, PathBuf),
}

#[derive(Clone)]
pub struct DeletePlan {
    target: DeleteTarget,
    pub path: PathBuf,
    pub name: String,
    pub bytes: u64,
    pub external: bool,
    stamp: Stamp,
}

pub(crate) fn deleted_records(value: &str) -> Result<BTreeSet<String>> {
    if value.is_empty() {
        return Ok(BTreeSet::new());
    }
    Ok(serde_json::from_str(value)?)
}

fn deleted_id(path: &Path) -> String {
    use sha2::{Digest, Sha256};

    // Canonicalize the parent so the key still matches after unlinking the file.
    let normalized = path
        .parent()
        .zip(path.file_name())
        .map(|(parent, name)| canonical(parent).join(name))
        .unwrap_or_else(|| path.to_owned());
    #[cfg(windows)]
    let normalized = windows_path(&normalized)
        .unwrap_or_else(|| normalized.to_string_lossy().into_owned())
        .to_ascii_lowercase();
    #[cfg(not(windows))]
    let normalized = normalized.to_string_lossy();
    hex::encode(Sha256::digest(normalized.as_bytes()))
}

// The marker is device-local. Never serialize it as a shared attachment reference.
pub(crate) fn is_manually_missing(path: &Path, deleted: &BTreeSet<String>) -> bool {
    path.symlink_metadata()
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        && deleted.contains(&deleted_id(path))
}

pub fn clear_manual_deletion(lib: &Library, path: &Path) -> Result<()> {
    let mut deleted = deleted_records(&lib.setting(DELETED_KEY)?)?;
    if deleted.remove(&deleted_id(path)) {
        lib.set_setting(DELETED_KEY, &serde_json::to_string(&deleted)?)?;
    }
    Ok(())
}

pub fn plan_delete(lib: &Library, target: DeleteTarget) -> Result<DeletePlan> {
    let (path, name) = delete_target(lib, &target)?;
    let stamp = file_stamp(&path)?;
    Ok(DeletePlan {
        target,
        name,
        bytes: stamp.bytes,
        external: managed(lib, &path).is_err(),
        path,
        stamp,
    })
}

fn delete_target(lib: &Library, target: &DeleteTarget) -> Result<(PathBuf, String)> {
    if let DeleteTarget::Video(id, _) = target {
        let videos = crate::video_library::Collection::load_read_only(lib)?;
        ensure!(
            !videos.items.iter().any(|v| v.id == *id && v.keep_local),
            "此视频已开启「保留本机」，请先关闭后再删除本机文件"
        );
    }
    let (_, path, name, protected) = inventory(lib, false)?
        .into_iter()
        .find(|(owner, path, _, _)| match (target, owner) {
            (DeleteTarget::Audio(id), Owner::Audio(owner)) => id == owner,
            (DeleteTarget::Video(id, selected), Owner::Video(owner, _)) => {
                id == owner && same_path(selected, path)
            }
            _ => false,
        })
        .context("找不到对应的本机媒体文件，请重新选择")?;
    ensure!(!protected, "此文件被其他记录或闪卡引用，无法单独删除");
    Ok((path, name))
}

impl DeletePlan {
    pub fn matches_path(&self, path: &Path) -> bool {
        same_path(path, &self.path) || canonical(path) == canonical(&self.path)
    }

    pub fn matches_target(&self, target: &DeleteTarget) -> bool {
        match (&self.target, target) {
            (DeleteTarget::Audio(left), DeleteTarget::Audio(right)) => left == right,
            (DeleteTarget::Video(left, _), DeleteTarget::Video(right, path)) => {
                left == right && self.matches_path(path)
            }
            _ => false,
        }
    }

    pub fn delete(&self, lib: &Library) -> Result<()> {
        let (path, _) = delete_target(lib, &self.target)?;
        ensure!(
            same_path(&path, &self.path) && file_stamp(&path)? == self.stamp,
            "文件已变化，请重新确认删除"
        );
        let normalized = canonical(&path);
        let previous = lib.setting(DELETED_KEY)?;
        let mut deleted = deleted_records(&previous)?;
        deleted.insert(deleted_id(&path));
        lib.set_setting(DELETED_KEY, &serde_json::to_string(&deleted)?)?;
        let attempt = (|| -> Result<()> {
            // Windows can hold the file briefly while mpv finishes stopping.
            let retry_until = std::time::Instant::now() + std::time::Duration::from_millis(250);
            loop {
                ensure!(
                    file_stamp(&path)? == self.stamp,
                    "文件已变化，请重新确认删除"
                );
                match fs::remove_file(&path) {
                    Ok(()) => return Ok(()),
                    Err(error)
                        if cfg!(windows)
                            && matches!(error.raw_os_error(), Some(5 | 32 | 33))
                            && std::time::Instant::now() < retry_until =>
                    {
                        std::thread::sleep(std::time::Duration::from_millis(25));
                    }
                    Err(error) => {
                        return Err(error).context("无法删除文件，请检查是否被其他程序占用");
                    }
                }
            }
        })();
        if let Err(error) = attempt {
            lib.set_setting(DELETED_KEY, &previous)?;
            return Err(error);
        }
        if matches!(self.target, DeleteTarget::Video(..)) {
            crate::video_model::mark_location_missing(lib, &path, &normalized)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
enum Owner {
    Audio(String),
    Video(String, Option<u32>),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Released {
    path: PathBuf,
    owner: Owner,
    pub name: String,
    pub version: String,
    pub date: String,
    scope: String,
    reference: String,
    sha256: String,
    bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp {
    bytes: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
    #[cfg(windows)]
    identity: (u32, u32, u32),
}

#[derive(Clone, Debug)]
struct Candidate {
    record: Released,
    stamp: Stamp,
}

#[derive(Clone, Debug, Default)]
pub struct Preview {
    candidates: Vec<Candidate>,
    pub retained: Vec<(String, &'static str)>,
}
impl Preview {
    pub fn files(&self) -> usize {
        self.candidates.len()
    }
    pub fn bytes(&self) -> u64 {
        self.candidates.iter().map(|item| item.record.bytes).sum()
    }
    pub fn eligible(&self) -> impl Iterator<Item = &Released> {
        self.candidates.iter().map(|item| &item.record)
    }
}

#[derive(Default)]
pub struct ResultSummary {
    pub files: usize,
    pub bytes: u64,
    pub skipped: usize,
}

fn local_path(uri: &str) -> Option<PathBuf> {
    if uri.is_empty() {
        return None;
    }
    if uri.starts_with("file:") {
        return url::Url::parse(uri).ok()?.to_file_path().ok();
    }
    Some(PathBuf::from(uri))
}

fn owners(
    rows: &[Row],
    videos: Option<&crate::video_library::Collection>,
) -> Vec<(Owner, PathBuf, String, bool)> {
    let mut items: Vec<_> = rows
        .iter()
        .filter_map(|row| {
            Some((
                Owner::Audio(text(row, "id")),
                local_path(&text(row, "audio_uri"))?,
                text(row, "name"),
                false,
            ))
        })
        .collect();
    if let Some(videos) = videos {
        for video in &videos.items {
            if let Some(series) = &video.series {
                for part in &series.parts {
                    if let Some(path) = &part.path {
                        items.push((
                            Owner::Video(video.id.clone(), Some(part.number)),
                            path.clone(),
                            format!("{} · {}", video.title, part.title),
                            video.keep_local,
                        ));
                    }
                }
                // The primary path normally aliases a part of this same item.
                if series
                    .parts
                    .iter()
                    .any(|p| p.path.as_ref() == Some(&video.path))
                {
                    continue;
                }
            }
            items.push((
                Owner::Video(video.id.clone(), None),
                video.path.clone(),
                video.title.clone(),
                video.keep_local || video.series.is_some(),
            ));
        }
    }
    items
}

#[cfg(windows)]
fn windows_path(path: &Path) -> Option<String> {
    let text = path.to_str()?.replace('/', "\\");
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        return Some(format!(r"\\{unc}"));
    }
    Some(text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned())
}

fn same_path(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    return match (windows_path(left), windows_path(right)) {
        (Some(left), Some(right)) => left.eq_ignore_ascii_case(&right),
        _ => false,
    };
    #[cfg(not(windows))]
    return left == right;
}

fn managed(lib: &Library, path: &Path) -> Result<()> {
    ensure_managed_parent(lib, path, false)
}

fn ensure_managed_parent(lib: &Library, path: &Path, create: bool) -> Result<()> {
    #[cfg(not(windows))]
    let relative = path.strip_prefix(&lib.root)?;
    #[cfg(windows)]
    let windows_relative = {
        let normalized = windows_path(path).context("媒体路径无效")?;
        let root = windows_path(&lib.root).context("资料库路径无效")?;
        let root = root.trim_end_matches('\\');
        let (head, tail) = normalized
            .split_at_checked(root.len())
            .context("媒体路径无效")?;
        ensure!(head.eq_ignore_ascii_case(root), "媒体路径越过应用目录");
        tail.strip_prefix('\\')
            .context("媒体路径越过应用目录")?
            .to_owned()
    };
    #[cfg(windows)]
    let relative = Path::new(&windows_relative);
    let mut components = relative.components();
    let root = components.next().context("路径缺失")?;
    ensure!(
        ["media", "downloads", "recordings"].iter().any(|name| root
            .as_os_str()
            .to_str()
            .is_some_and(|value| value.eq_ignore_ascii_case(name))),
        "路径越过媒体目录"
    );
    let mut current = lib.root.join(root);
    let parts: Vec<_> = components.collect();
    ensure!(
        !parts.is_empty()
            && parts
                .iter()
                .all(|part| matches!(part, std::path::Component::Normal(_))),
        "媒体路径无效"
    );
    for part in parts {
        let metadata = match fs::symlink_metadata(&current) {
            Err(error) if create && error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&current)?;
                fs::symlink_metadata(&current)?
            }
            result => result?,
        };
        ensure!(metadata.is_dir() && !is_link(&metadata), "媒体目录含有链接");
        current.push(part);
    }
    Ok(())
}

fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Includes junctions and other reparse points.
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.file_type().is_symlink()
}

fn media_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "mp4"
                    | "mkv"
                    | "webm"
                    | "mov"
                    | "m4v"
                    | "flv"
                    | "avi"
                    | "wmv"
                    | "ts"
                    | "mp3"
                    | "m4a"
                    | "wav"
                    | "aac"
                    | "flac"
                    | "ogg"
                    | "opus"
                    | "aiff"
                    | "aif"
                    | "caf"
                    | "wma"
                    | "m4b"
                    | "amr"
            )
        })
}

fn report_unowned(
    dir: &Path,
    known: &BTreeSet<PathBuf>,
    plan: &mut Preview,
    cancel: &Cancel,
) -> Result<()> {
    if !fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir() && !is_link(&meta)) {
        return Ok(());
    }
    for entry in fs::read_dir(dir)?.filter_map(std::result::Result::ok) {
        check_cancel(cancel)?;
        let path = entry.path();
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if is_link(&metadata) {
            continue;
        }
        if metadata.is_dir() {
            report_unowned(&path, known, plan, cancel)?;
        } else if metadata.is_file() && media_extension(&path) && !known.contains(&canonical(&path))
        {
            plan.retained
                .push((entry.file_name().to_string_lossy().into_owned(), "unowned"));
        }
    }
    Ok(())
}

fn stamp(lib: &Library, path: &Path) -> Result<Stamp> {
    managed(lib, path)?;
    file_stamp(path)
}

fn file_stamp(path: &Path) -> Result<Stamp> {
    ensure!(
        path.is_absolute() && media_extension(path),
        "媒体路径或格式不受支持"
    );
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file() && !is_link(&meta) && meta.len() > 0,
        "媒体文件不可用"
    );
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    #[cfg(unix)]
    ensure!(meta.nlink() == 1, "媒体存在硬链接");
    Ok(Stamp {
        bytes: meta.len(),
        modified: meta.modified()?,
        created: meta.created().ok(),
        #[cfg(unix)]
        identity: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
        #[cfg(windows)]
        identity: windows_identity(path)?,
    })
}

#[cfg(windows)]
fn windows_identity(path: &Path) -> Result<(u32, u32, u32)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };

    let handle = fs::File::open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(handle.as_raw_handle(), &mut info) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    ensure!(info.nNumberOfLinks == 1, "媒体存在硬链接");
    Ok((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

fn current_owners(lib: &Library) -> Result<Vec<(Owner, PathBuf, String, bool)>> {
    let videos = crate::video_library::Collection::load_read_only(lib)?;
    Ok(owners(&lib.list("listening_audios")?, Some(&videos)))
}

fn inventory(lib: &Library, protect_linked: bool) -> Result<Vec<(Owner, PathBuf, String, bool)>> {
    let data = lib.vault()?;
    let videos = crate::video_library::Collection::load_read_only(lib)?;
    let mut items = owners(&data["listening_audios"], Some(&videos));
    let (uses, complete) = media_uses(&data, &items);
    for (_, path, _, protected) in &mut items {
        *protected = (protect_linked && *protected) || !complete || uses[&canonical(path)] != 1;
    }
    Ok(items)
}

fn media_uses(
    data: &BTreeMap<String, Vec<Row>>,
    items: &[(Owner, PathBuf, String, bool)],
) -> (BTreeMap<PathBuf, usize>, bool) {
    let mut uses = BTreeMap::<PathBuf, usize>::new();
    for (_, path, _, _) in items {
        *uses.entry(canonical(path)).or_default() += 1;
    }
    let mut count = |uri: &str| {
        if let Some(path) = local_path(uri) {
            *uses.entry(canonical(&path)).or_default() += 1;
        }
    };
    for spec in crate::data::schema::TABLES {
        for row in &data[spec.name] {
            for field in spec.media {
                if (spec.name, *field) != ("listening_audios", "audio_uri") {
                    count(&text(row, field));
                }
            }
        }
    }
    let mut complete = true;
    for (table, field) in [("discover_favorites", "uri"), ("ai_records", "path")] {
        for row in &data[table] {
            if table == "ai_records" && text(row, "kind") != "speaking_question" {
                continue;
            }
            let Ok(payload) = serde_json::from_str::<serde_json::Value>(&text(row, "payload"))
            else {
                complete = false;
                continue;
            };
            if let Some(uri) = payload["audio"][field].as_str() {
                count(uri);
            }
        }
    }
    (uses, complete)
}

#[derive(Clone)]
pub struct UnreferencedVideo {
    pub path: PathBuf,
    pub name: String,
    pub bytes: u64,
    stamp: Stamp,
}

fn protected_cache_paths(lib: &Library, active: &[PathBuf]) -> Result<BTreeSet<PathBuf>> {
    let data = lib.vault()?;
    let videos = crate::video_library::Collection::load_read_only(lib)?;
    let items = owners(&data["listening_audios"], Some(&videos));
    let (uses, complete) = media_uses(&data, &items);
    ensure!(complete, "学习记录中含有无法验证的文件引用，无法清理缓存");
    let mut paths: BTreeSet<_> = uses.into_keys().collect();
    paths.extend(active.iter().map(|path| canonical(path)));
    paths.extend(
        crate::video_model::referenced_locations(lib)?
            .iter()
            .map(|path| canonical(path)),
    );
    for row in &data["ai_records"] {
        if text(row, "kind") == "clip_origin" {
            let payload: serde_json::Value =
                serde_json::from_str(&text(row, "payload")).context("无法验证闪卡的视频来源")?;
            if payload["source"]["page"] == "video"
                && let Some(path) = payload["source"]["key"]
                    .as_str()
                    .filter(|path| Path::new(path).is_absolute())
            {
                paths.insert(canonical(Path::new(path)));
            }
        }
    }
    if let Some(series) = crate::bilibili::Series::load(lib)? {
        paths.extend(
            series
                .parts
                .into_iter()
                .filter_map(|part| part.path)
                .map(|path| canonical(&path)),
        );
    }

    let position = lib.setting("last_video_position")?;
    if !position.is_empty() {
        let position: serde_json::Value =
            serde_json::from_str(&position).context("无法验证最近播放的视频")?;
        if let Some(path) = position["path"].as_str() {
            paths.insert(canonical(Path::new(path)));
        }
    }
    let progress = lib.setting(crate::video_progress::KEY)?;
    if !progress.is_empty() {
        let progress: serde_json::Value =
            serde_json::from_str(&progress).context("无法验证视频进度引用")?;
        if let Some(path) = progress["recent"]
            .as_str()
            .and_then(|key| key.strip_prefix("f:"))
        {
            paths.insert(canonical(Path::new(path)));
        }
        if let Some(items) = progress["items"].as_object() {
            paths.extend(
                items
                    .keys()
                    .filter_map(|key| key.strip_prefix("f:"))
                    .map(|path| canonical(Path::new(path))),
            );
        }
    }
    Ok(paths)
}

fn download_cache_stamp(lib: &Library, path: &Path) -> Result<Stamp> {
    use crate::{process::VideoSource, video_source::Origin};
    let directory = path.parent().context("下载缓存目录无效")?;
    let provider = directory.parent().context("下载缓存目录无效")?;
    ensure!(
        provider
            .parent()
            .is_some_and(|parent| same_path(parent, &lib.root.join("downloads"))),
        "不是 Clarora 下载缓存"
    );
    let provider_name = provider
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let entry = directory
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let key = entry.strip_prefix("v2-").unwrap_or(entry);
    ensure!(
        key.len() == 64
            && key.bytes().all(|byte| byte.is_ascii_hexdigit())
            && (matches!(provider_name, "remote-bilibili" | "remote-source")
                || VideoSource::from_cache_folder(provider_name).is_some()),
        "不是已发布的下载缓存"
    );
    let stamp = stamp(lib, path)?;
    ensure!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                [
                    "mp4", "mkv", "webm", "mov", "m4v", "flv", "avi", "wmv", "ts",
                ]
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
            }),
        "不是视频缓存"
    );
    let bounded_file = |marker: &Path, max: u64| {
        fs::symlink_metadata(marker)
            .is_ok_and(|meta| meta.is_file() && !is_link(&meta) && meta.len() <= max)
    };
    let completed_marker = directory.join("completed");
    let completed = bounded_file(&completed_marker, 4096)
        && fs::read_to_string(&completed_marker)
            .ok()
            .is_some_and(|name| {
                path.file_name().and_then(|name| name.to_str()) == Some(name.as_str())
            });
    let sidecar = Origin::sidecar_path(path).context("视频文件名不受支持")?;
    let verified_sidecar = (bounded_file(&sidecar, 65536)
        || (sidecar
            .symlink_metadata()
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
            && bounded_file(&directory.join(".clarora-video-source.json"), 65536)))
        && Origin::read_sidecar(path)
            .is_some_and(|origin| crate::video_source::media_matches_origin(path, &origin));
    ensure!(completed || verified_sidecar, "缺少可验证的下载缓存来源");
    Ok(stamp)
}

pub fn preview_unreferenced_video(
    lib: &Library,
    active: &[PathBuf],
    cancel: &Cancel,
) -> Result<Vec<UnreferencedVideo>> {
    let protected = protected_cache_paths(lib, active)?;
    let root = lib.root.join("downloads");
    let Ok(metadata) = fs::symlink_metadata(&root) else {
        return Ok(Vec::new());
    };
    ensure!(
        metadata.is_dir() && !is_link(&metadata),
        "下载缓存目录不可用"
    );
    let mut candidates = Vec::new();
    for provider in fs::read_dir(root)?.flatten() {
        check_cancel(cancel)?;
        if !fs::symlink_metadata(provider.path()).is_ok_and(|meta| meta.is_dir() && !is_link(&meta))
        {
            continue;
        }
        let Ok(entries) = fs::read_dir(provider.path()) else {
            continue;
        };
        for entry in entries.flatten() {
            check_cancel(cancel)?;
            if !fs::symlink_metadata(entry.path())
                .is_ok_and(|meta| meta.is_dir() && !is_link(&meta))
            {
                continue;
            }
            let Ok(files) = fs::read_dir(entry.path()) else {
                continue;
            };
            for file in files.flatten() {
                check_cancel(cancel)?;
                let path = file.path();
                if protected.contains(&canonical(&path)) {
                    continue;
                }
                if let Ok(stamp) = download_cache_stamp(lib, &path) {
                    candidates.push(UnreferencedVideo {
                        path,
                        name: file.file_name().to_string_lossy().into_owned(),
                        bytes: stamp.bytes,
                        stamp,
                    });
                }
            }
        }
    }
    candidates.sort_by(|left, right| {
        right
            .bytes
            .cmp(&left.bytes)
            .then_with(|| left.path.cmp(&right.path))
    });
    Ok(candidates)
}

fn cache_publish_lock(lib: &Library, path: &Path) -> Result<Option<fs::File>> {
    managed(lib, path)?;
    let provider = path.ancestors().nth(2).context("下载缓存目录无效")?;
    let lock_path = provider.join(".publish.lock");
    let metadata = match fs::symlink_metadata(&lock_path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    ensure!(metadata.is_file() && !is_link(&metadata), "下载缓存锁无效");
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(lock_path)?;
    fs2::FileExt::try_lock_exclusive(&lock).context("下载缓存正在更新")?;
    Ok(Some(lock))
}

pub fn clean_unreferenced_video(
    lib: &Library,
    candidates: &[UnreferencedVideo],
    active: &[PathBuf],
    cancel: &Cancel,
) -> Result<ResultSummary> {
    check_cancel(cancel)?;
    let protected = protected_cache_paths(lib, active)?;
    let mut summary = ResultSummary::default();
    for entry in candidates {
        check_cancel(cancel)?;
        // Match the downloader lock where present, and revalidate the path and
        // the file stamp while holding it through the unlink.
        let Ok(_lock) = cache_publish_lock(lib, &entry.path) else {
            summary.skipped += 1;
            continue;
        };
        if protected.contains(&canonical(&entry.path))
            || download_cache_stamp(lib, &entry.path).ok().as_ref() != Some(&entry.stamp)
            || fs::remove_file(&entry.path).is_err()
        {
            summary.skipped += 1;
        } else {
            summary.files += 1;
            summary.bytes += entry.bytes;
        }
    }
    Ok(summary)
}

pub(crate) fn records(value: &str) -> Result<Vec<Released>> {
    if value.is_empty() {
        return Ok(Vec::new());
    }
    Ok(serde_json::from_str(value)?)
}

pub fn released(lib: &Library) -> Result<Vec<Released>> {
    let records = records(&lib.setting(RELEASED_KEY)?)?;
    if records.is_empty() {
        return Ok(records);
    }
    let items: BTreeSet<_> = current_owners(lib)?
        .into_iter()
        .map(|(owner, path, _, _)| (owner, path))
        .collect();
    Ok(records
        .into_iter()
        .filter(|item| {
            item.path
                .symlink_metadata()
                .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
                && items
                    .iter()
                    .any(|(owner, path)| owner == &item.owner && item.is_path(path))
        })
        .collect())
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.)
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.)
    } else {
        format!("{bytes} B")
    }
}

impl Released {
    pub fn size_label(&self) -> String {
        format_bytes(self.bytes)
    }

    pub(crate) fn is_path(&self, path: &Path) -> bool {
        same_path(&self.path, path)
    }
}

// Read-only scan. Attachments are compared by owner, byte length and content.
pub fn preview(
    lib: &Library,
    storage: Option<&Storage>,
    active: &[PathBuf],
    cancel: &Cancel,
) -> Result<Preview> {
    let mut plan = Preview::default();
    let mut pending = Vec::new();
    let mut seen = BTreeSet::new();
    for (owner, path, name, protected) in inventory(lib, true)? {
        check_cancel(cancel)?;
        if !seen.insert(canonical(&path)) || !path.exists() {
            continue;
        }
        if protected
            || active
                .iter()
                .any(|item| canonical(item) == canonical(&path))
        {
            plan.retained.push((name, "protected"));
        } else if let Ok(stamp) = stamp(lib, &path) {
            pending.push((owner, path, name, stamp));
        } else {
            plan.retained.push((name, "protected"));
        }
    }
    for dir in ["media", "downloads", "recordings"] {
        report_unowned(&lib.root.join(dir), &seen, &mut plan, cancel)?;
    }
    if pending.is_empty() {
        return Ok(plan);
    }
    let Some(storage) = storage else {
        plan.retained.extend(
            pending
                .into_iter()
                .map(|(_, _, name, _)| (name, "configure")),
        );
        return Ok(plan);
    };
    if !storage.incremental_supported() {
        plan.retained.extend(
            pending
                .into_iter()
                .map(|(_, _, name, _)| (name, "cannot-pin")),
        );
        return Ok(plan);
    }
    let session = cloud::Session::new(storage, cancel)?;
    let (catalog, _) = session.catalog()?;
    let mut remotes: Vec<_> = catalog.snapshots.values().collect();
    remotes.sort_by_key(|remote| std::cmp::Reverse(&remote.created_at));
    let mut unresolved = Vec::new();
    for (owner, path, name, stamp) in pending {
        let digest = crate::backup::local_media_hash(&path, cancel)?;
        unresolved.push((owner, path, name, stamp, digest, "unbacked"));
    }
    let mut checked_attachments = Vec::new();
    for remote in remotes {
        if unresolved.is_empty() {
            break;
        }
        let snapshot = match session.read_snapshot(remote) {
            Ok(snapshot) => snapshot,
            Err(_) => {
                for (_, _, _, _, _, reason) in &mut unresolved {
                    *reason = "unverified";
                }
                continue;
            }
        };
        let videos = snapshot
            .manifest
            .library
            .as_ref()
            .and_then(|state| state.videos.as_ref());
        let audio_rows = snapshot
            .manifest
            .data
            .get("listening_audios")
            .map_or(&[][..], Vec::as_slice);
        let references: BTreeMap<_, _> = owners(audio_rows, videos)
            .into_iter()
            .map(|(owner, path, _, _)| (owner, path))
            .collect();
        let mut next = Vec::new();
        for (owner, path, name, stamp, digest, mut reason) in unresolved {
            check_cancel(cancel)?;
            if let Some(reference) = references.get(&owner).and_then(|p| p.to_str()) {
                if let Some(attachment) = snapshot.attachments.get(reference) {
                    if attachment.length == stamp.bytes && attachment.sha256 == digest {
                        if checked_attachments.contains(attachment)
                            || session.verify_local_media(attachment).is_ok()
                        {
                            checked_attachments.push(attachment.clone());
                            plan.candidates.push(Candidate {
                                record: Released {
                                    path,
                                    owner,
                                    name,
                                    version: remote.key.clone(),
                                    date: remote.created_at.clone(),
                                    scope: session.scope(),
                                    reference: reference.into(),
                                    sha256: digest,
                                    bytes: stamp.bytes,
                                },
                                stamp,
                            });
                            continue;
                        }
                        reason = "unverified";
                    } else if reason != "unverified" {
                        reason = "changed";
                    }
                } else if reference.starts_with("source:") && reason == "unbacked" {
                    reason = "link";
                }
            }
            next.push((owner, path, name, stamp, digest, reason));
        }
        unresolved = next;
    }
    check_cancel(cancel)?;
    plan.retained.extend(
        unresolved
            .into_iter()
            .map(|(_, _, name, _, _, reason)| (name, reason)),
    );
    Ok(plan)
}

pub struct VerifiedRelease {
    candidates: Vec<Candidate>,
    skipped: usize,
    scope: String,
    storage: Storage,
    pins: Vec<String>,
}

impl Drop for VerifiedRelease {
    fn drop(&mut self) {
        if self.pins.is_empty() {
            return;
        }
        let storage = self.storage.clone();
        let pins = std::mem::take(&mut self.pins);
        // Releasing a cloud pin must not block the UI.
        std::thread::spawn(move || {
            let cancel = crate::process::cancel_token();
            if let Ok(session) = cloud::Session::new(&storage, &cancel) {
                for pin in pins {
                    session.release(&pin);
                }
            }
        });
    }
}

pub fn verify(
    lib: &Library,
    storage: &Storage,
    plan: Preview,
    cancel: &Cancel,
) -> Result<VerifiedRelease> {
    let session = cloud::Session::new(storage, cancel)?;
    let scope = session.scope();
    ensure!(
        plan.candidates
            .iter()
            .all(|item| item.record.scope == scope),
        "存储目标已切换，请重新检查"
    );
    session.verify_cas()?;
    let mut verified = VerifiedRelease {
        candidates: Vec::new(),
        skipped: 0,
        scope,
        storage: storage.clone(),
        pins: Vec::new(),
    };
    let mut snapshots = BTreeMap::new();
    for candidate in plan.candidates {
        check_cancel(cancel)?;
        let record = &candidate.record;
        let checked = (|| -> Result<()> {
            let entry = snapshots.entry(record.version.clone());
            let snapshot = match entry {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let (catalog, _) = session.catalog()?;
                    let remote = catalog
                        .snapshots
                        .values()
                        .find(|r| r.key == record.version)
                        .context("备份版本已清理")?;
                    let snapshot = session.read_snapshot(remote)?;
                    verified.pins.push(
                        session.pin(cloud::object_keys(&snapshot), Some(record.version.clone()))?,
                    );
                    entry.insert(snapshot)
                }
            };
            session.verify_local_media(attachment(snapshot, record)?)?;
            ensure!(
                stamp(lib, &record.path)? == candidate.stamp
                    && crate::backup::local_media_hash(&record.path, cancel)? == record.sha256,
                "本机文件已改变"
            );
            Ok(())
        })();
        if checked.is_ok() {
            verified.candidates.push(candidate);
        } else {
            verified.skipped += 1;
        }
    }
    check_cancel(cancel)?;
    Ok(verified)
}

fn attachment<'a>(
    snapshot: &'a cloud::Snapshot,
    record: &Released,
) -> Result<&'a cloud::Attachment> {
    let item = snapshot
        .attachments
        .get(&record.reference)
        .context("备份附件缺失")?;
    ensure!(
        item.length == record.bytes && item.sha256 == record.sha256,
        "备份附件已变化"
    );
    Ok(item)
}

/// Run immediately on the app controller thread after checking active workers.
pub fn release(
    lib: &Library,
    storage: &Storage,
    verified: VerifiedRelease,
    active: &[PathBuf],
) -> Result<ResultSummary> {
    let items: BTreeMap<_, _> = inventory(lib, true)?
        .into_iter()
        .map(|(owner, path, _, protected)| (owner, (path, protected)))
        .collect();
    let mut saved = records(&lib.setting(RELEASED_KEY)?)?;
    saved.retain(|entry| {
        items
            .get(&entry.owner)
            .is_some_and(|(path, _)| entry.is_path(path))
    });
    ensure!(
        cloud::Session::storage_scope(storage) == verified.scope,
        "存储目标已切换，请重新检查"
    );
    let mut result = ResultSummary {
        skipped: verified.skipped,
        ..Default::default()
    };
    for candidate in &verified.candidates {
        let record = &candidate.record;
        if !items
            .get(&record.owner)
            .is_some_and(|(path, protected)| !protected && record.is_path(path))
            || active
                .iter()
                .any(|item| canonical(item) == canonical(&record.path))
            || stamp(lib, &record.path).ok().as_ref() != Some(&candidate.stamp)
        {
            result.skipped += 1;
            continue;
        }
        // Journal before atomic unlink. If interrupted before unlink, the file
        // still exists. If interrupted after it, the recovery pointer is durable.
        let mut next = saved.clone();
        next.retain(|item| !item.is_path(&record.path));
        next.push(record.clone());
        if save_records(lib, &next).is_err() {
            result.skipped += 1;
            continue;
        }
        if stamp(lib, &record.path).ok().as_ref() != Some(&candidate.stamp)
            || fs::remove_file(&record.path).is_err()
        {
            save_records(lib, &saved).context("本机文件保留，恢复记录回写失败")?;
            result.skipped += 1;
            continue;
        }
        saved = next;
        result.files += 1;
        result.bytes += record.bytes;
    }
    Ok(result)
}

fn save_records(lib: &Library, records: &[Released]) -> Result<()> {
    lib.set_setting(RELEASED_KEY, &serde_json::to_string(records)?)
}

pub fn restore(lib: &Library, storage: &Storage, item: &Released, cancel: &Cancel) -> Result<()> {
    ensure_managed_parent(lib, &item.path, true)?;
    ensure!(
        item.path
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
        "本机路径已有文件"
    );
    ensure!(
        current_owners(lib)?
            .iter()
            .any(|(owner, path, _, _)| owner == &item.owner && item.is_path(path)),
        "原条目已移除"
    );
    let session = cloud::Session::new(storage, cancel)?;
    ensure!(session.scope() == item.scope, "请切回保存该备份的存储配置");
    let (catalog, _) = session.catalog()?;
    let remote = catalog
        .snapshots
        .values()
        .find(|remote| remote.key == item.version)
        .context("备份版本不存在或已清理")?;
    let snapshot = session.read_snapshot(remote)?;
    let target = tempfile::tempdir_in(item.path.parent().context("媒体路径无效")?)?;
    let staged = target.path().join("verified");
    session.restore_local_media(attachment(&snapshot, item)?, &staged)?;
    check_cancel(cancel)?;
    managed(lib, &item.path)?;
    ensure!(
        current_owners(lib)?
            .iter()
            .any(|(owner, path, _, _)| owner == &item.owner && item.is_path(path)),
        "原条目已移除"
    );
    // Atomic install without overwriting a new local file at the same path.
    install_verified(&staged, &item.path)?;
    let mut entries = records(&lib.setting(RELEASED_KEY)?)?;
    entries.retain(|entry| !entry.is_path(&item.path));
    save_records(lib, &entries)?;
    Ok(())
}

fn install_verified(staged: &Path, target: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let from = CString::new(staged.as_os_str().as_bytes())?;
        let to = CString::new(target.as_os_str().as_bytes())?;
        if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
        let from: Vec<u16> = staged.as_os_str().encode_wide().chain([0]).collect();
        let to: Vec<u16> = target.as_os_str().encode_wide().chain([0]).collect();
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    fs::hard_link(staged, target)?;
    Ok(())
}
