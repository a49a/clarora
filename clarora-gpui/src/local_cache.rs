//! Explicit local media-cache cleanup. Remote backups are untouched; the
//! library records and their cloud attachments stay in place.
use crate::data::Library;
use anyhow::Result;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default)]
pub struct CacheReport {
    pub files: usize,
    pub bytes: u64,
}

const MEDIA_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "webm", "mov", "m4v", "flv", "avi", "wmv", "ts", "mp3", "m4a", "wav", "aac",
    "flac", "ogg", "opus",
];

fn is_media(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| MEDIA_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

fn is_video_sidecar(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.ends_with(".clarora-video-source.json"))
}

fn collect(root: &Path, report: &mut CacheReport, delete: bool) -> Result<()> {
    let Ok(entries) = fs::read_dir(root) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, report, delete)?;
            if delete {
                let _ = fs::remove_dir(&path);
            }
            continue;
        }
        if !path.is_file() || !(is_media(&path) || is_video_sidecar(&path)) {
            continue;
        }
        let length = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
        let removed = delete && fs::remove_file(&path).is_ok();
        if !delete || removed {
            report.files += 1;
            report.bytes += length;
        }
    }
    Ok(())
}

/// Estimate the local media files that `clear` would remove.
pub fn report(lib: &Library) -> Result<CacheReport> {
    let mut report = CacheReport::default();
    for directory in ["media", "downloads", "recordings"] {
        collect(&lib.root.join(directory), &mut report, false)?;
    }
    Ok(report)
}

/// Delete local audio/video files and video sidecars. Database rows, progress,
/// subtitles and remote backup versions are deliberately left untouched.
pub fn clear(lib: &Library) -> Result<CacheReport> {
    let mut report = CacheReport::default();
    for directory in ["media", "downloads", "recordings"] {
        collect(&lib.root.join(directory), &mut report, true)?;
    }
    Ok(report)
}

/// Root directories shown to the user.
pub fn directories(lib: &Library) -> Vec<PathBuf> {
    ["media", "downloads", "recordings"]
        .into_iter()
        .map(|name| lib.root.join(name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn clear_removes_only_local_media_and_keeps_database() {
        let root = std::env::temp_dir().join(format!("clarora-cache-{}", crate::data::id()));
        let lib = Library::open(root.clone()).expect("library");
        fs::create_dir_all(root.join("media/sub")).unwrap();
        fs::create_dir_all(root.join("downloads/remote")).unwrap();
        let video = root.join("media/sub/lesson.mp4");
        let audio = root.join("downloads/remote/track.mp3");
        let subtitle = root.join("media/sub/lesson.srt");
        fs::File::create(&video)
            .unwrap()
            .write_all(b"video")
            .unwrap();
        fs::File::create(&audio)
            .unwrap()
            .write_all(b"audio")
            .unwrap();
        fs::File::create(&subtitle)
            .unwrap()
            .write_all(b"subtitle")
            .unwrap();
        let before = report(&lib).unwrap();
        assert_eq!(before.files, 2);
        let cleared = clear(&lib).unwrap();
        assert_eq!(cleared.files, 2);
        assert!(!video.exists());
        assert!(!audio.exists());
        assert!(subtitle.exists());
        assert!(root.join("clarora.db").is_file());
        assert_eq!(report(&lib).unwrap().files, 0);
        let _ = fs::remove_dir_all(root);
    }
}
