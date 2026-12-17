//! Quick notes captured during focus so thoughts survive the session.
use crate::data::{Library, Row, id, text};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    io::Cursor,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

pub const MAX_CHARS: usize = 20_000;
pub const MAX_IMAGES: usize = 4;
pub const MAX_IMAGE_BYTES: u64 = 15 * 1024 * 1024;
const MAX_IMAGE_PIXELS: u64 = 40_000_000;
const THUMBNAIL_SIDE: u32 = 160;

#[derive(Clone, Serialize)]
pub struct Note {
    pub id: String,
    pub created_ms: u64,
    pub body: String,
    /// Library-relative paths under `media/`, in display order.
    pub images: Vec<String>,
}

/// A validated image ready to be written beside a note. Non-portable clipboard
/// formats (TIFF/BMP) are converted to PNG before they reach the library.
#[derive(Clone)]
pub struct PreparedImage {
    pub bytes: Vec<u8>,
    pub extension: &'static str,
}

impl PreparedImage {
    pub fn from_path(path: &Path) -> Result<Self> {
        let size = fs::metadata(path)
            .with_context(|| format!("无法读取图片：{}", path.display()))?
            .len();
        ensure!(
            size > 0 && size <= MAX_IMAGE_BYTES,
            "单张图片需小于 15 MB 且不能为空"
        );
        Self::from_bytes(fs::read(path).context("无法读取图片")?)
    }

    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        ensure!(!bytes.is_empty(), "图片为空");
        ensure!(
            bytes.len() as u64 <= MAX_IMAGE_BYTES,
            "单张图片不能超过 15 MB"
        );
        let format = image::guess_format(&bytes).context("无法识别图片格式")?;
        let extension = match format {
            image::ImageFormat::Png => "png",
            image::ImageFormat::Jpeg => "jpg",
            image::ImageFormat::WebP => "webp",
            image::ImageFormat::Gif => "gif",
            image::ImageFormat::Tiff | image::ImageFormat::Bmp => {
                let decoded = decode(&bytes)?;
                let mut png = Cursor::new(Vec::new());
                decoded
                    .write_to(&mut png, image::ImageFormat::Png)
                    .context("无法保存图片")?;
                let png = png.into_inner();
                ensure!(png.len() as u64 <= MAX_IMAGE_BYTES, "图片转换后超过 15 MB");
                return Ok(Self {
                    bytes: png,
                    extension: "png",
                });
            }
            _ => bail!("仅支持 PNG、JPEG、WebP、GIF 图片"),
        };
        // Verify the image is decodable and bounded before it enters a note.
        decode(&bytes)?;
        Ok(Self { bytes, extension })
    }
}

fn decode(bytes: &[u8]) -> Result<image::DynamicImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .context("无法识别图片格式")?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().context("无法读取图片")?;
    ensure!(
        u64::from(image.width()) * u64::from(image.height()) <= MAX_IMAGE_PIXELS,
        "图片尺寸过大"
    );
    Ok(image)
}

/// Decode an already validated/prepared image for rendering. `max_side` keeps
/// list thumbnails small; previews pass `None` for full resolution.
pub fn render_image(bytes: &[u8], max_side: Option<u32>) -> Result<Arc<gpui::RenderImage>> {
    let decoded = decode(bytes)?;
    let rgba = match max_side {
        Some(max) if decoded.width() > max || decoded.height() > max => {
            let scale = max as f32 / decoded.width().max(decoded.height()) as f32;
            let width = (decoded.width() as f32 * scale).max(1.) as u32;
            let height = (decoded.height() as f32 * scale).max(1.) as u32;
            image::imageops::thumbnail(&decoded.to_rgba8(), width, height)
        }
        _ => decoded.to_rgba8(),
    };
    let mut rgba = rgba;
    // GPUI's directly supplied RenderImage expects BGRA pixels.
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
        rgba,
    )])))
}

pub fn thumbnail(bytes: &[u8]) -> Result<Arc<gpui::RenderImage>> {
    render_image(bytes, Some(THUMBNAIL_SIDE))
}

pub fn render_stored(
    lib: &Library,
    stored: &str,
    max_side: Option<u32>,
) -> Result<Arc<gpui::RenderImage>> {
    let path = image_path(lib, stored)?;
    let size = fs::metadata(&path)?.len();
    ensure!(size > 0 && size <= MAX_IMAGE_BYTES, "图片文件无效");
    render_image(&fs::read(path)?, max_side)
}

/// Standardized PNG bytes for a stored note image. PNG files are reused as-is
/// so copying never degrades them; JPEG/WebP/GIF (and other accepted formats)
/// are decoded once and re-encoded. Corrupt files fail instead of reaching the
/// clipboard, and the path goes through the same confined resolver as previews.
pub fn clipboard_png(lib: &Library, stored: &str) -> Result<Vec<u8>> {
    let path = image_path(lib, stored)?;
    let size = fs::metadata(&path)
        .with_context(|| format!("图片文件不存在：{stored}"))?
        .len();
    ensure!(size > 0 && size <= MAX_IMAGE_BYTES, "图片文件无效");
    let bytes = fs::read(&path).with_context(|| format!("无法读取图片：{stored}"))?;
    to_clipboard_png(bytes)
}

/// Convert already loaded image bytes to standard PNG for the clipboard.
pub fn to_clipboard_png(bytes: Vec<u8>) -> Result<Vec<u8>> {
    ensure!(!bytes.is_empty(), "图片为空");
    ensure!(bytes.len() as u64 <= MAX_IMAGE_BYTES, "图片不能超过 15 MB");
    let format = image::guess_format(&bytes).context("无法识别图片格式")?;
    ensure!(
        matches!(
            format,
            image::ImageFormat::Png
                | image::ImageFormat::Jpeg
                | image::ImageFormat::WebP
                | image::ImageFormat::Gif
                | image::ImageFormat::Tiff
                | image::ImageFormat::Bmp
        ),
        "不支持的图片格式"
    );
    // Decode once: it proves the file is intact before it reaches the system
    // clipboard, where a misleading broken payload would be hard to explain.
    let decoded = decode(&bytes).context("图片已损坏，无法复制")?;
    if format == image::ImageFormat::Png {
        return Ok(bytes);
    }
    let mut png = Cursor::new(Vec::new());
    decoded
        .write_to(&mut png, image::ImageFormat::Png)
        .context("无法转换图片")?;
    let png = png.into_inner();
    ensure!(
        !png.is_empty() && png.len() as u64 <= MAX_IMAGE_BYTES,
        "图片转换后超过 15 MB"
    );
    Ok(png)
}

/// Copy a saved note image to the system clipboard as PNG.
pub fn copy_image(lib: &Library, stored: &str) -> Result<()> {
    let png = clipboard_png(lib, stored)?;
    crate::clipboard_image::write_png(&png)
}

/// Save one note verbatim apart from outer whitespace. Notes are independent of
/// the timer transaction so a pause, interruption or app restart cannot lose them.
pub fn save(lib: &Library, body: &str, now: u64) -> Result<Note> {
    save_with_images(lib, body, &[], now)
}

fn validate_body(body: &str, image_count: usize) -> Result<&str> {
    let body = body.trim();
    ensure!(
        !body.is_empty() || image_count > 0,
        "先写下一点内容或添加一张图片再保存"
    );
    ensure!(
        body.chars().count() <= MAX_CHARS,
        "单条想法最多 {MAX_CHARS} 个字符"
    );
    ensure!(image_count <= MAX_IMAGES, "单条想法最多附加 4 张图片");
    Ok(body)
}

fn validate_prepared_images(images: &[PreparedImage]) -> Result<()> {
    for image in images {
        ensure!(
            ["png", "jpg", "jpeg", "webp", "gif"].contains(&image.extension),
            "不支持的图片格式"
        );
        ensure!(
            !image.bytes.is_empty() && image.bytes.len() as u64 <= MAX_IMAGE_BYTES,
            "图片文件无效"
        );
    }
    Ok(())
}

/// Write all prepared images or leave the media directory unchanged. Validating
/// first ensures a bad later image cannot leave earlier blobs orphaned.
fn write_prepared_images(
    lib: &Library,
    name_prefix: &str,
    images: &[PreparedImage],
) -> Result<(Vec<PathBuf>, Vec<String>)> {
    validate_prepared_images(images)?;
    let media = lib.root.join("media");
    let mut written = Vec::with_capacity(images.len());
    let mut stored = Vec::with_capacity(images.len());
    for (index, image) in images.iter().enumerate() {
        let name = format!("{name_prefix}-{index}.{}", image.extension);
        let target = media.join(&name);
        let mut file = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
        {
            Ok(file) => file,
            Err(error) => {
                // `open` failed, so this path belongs to someone else (or was
                // never created); never remove it while cleaning our batch.
                for path in written {
                    let _ = fs::remove_file(path);
                }
                return Err(error.into());
            }
        };
        let written_result = {
            use std::io::Write as _;
            file.write_all(&image.bytes).and_then(|()| file.sync_all())
        };
        drop(file);
        if let Err(error) = written_result {
            let _ = fs::remove_file(&target);
            for path in written {
                let _ = fs::remove_file(path);
            }
            return Err(error.into());
        }
        written.push(target);
        stored.push(format!("media/{name}"));
    }
    Ok((written, stored))
}

/// A file is shared only by explicit references; never remove another note's
/// attachment even if an old library duplicated the path.
fn remove_unreferenced_images(lib: &Library, db: &rusqlite::Connection, candidates: &[String]) {
    if candidates.is_empty() {
        return;
    }
    let Ok(mut query) = db.prepare("SELECT images FROM focus_notes") else {
        return;
    };
    let Ok(rows) = query.query_map([], |row| row.get::<_, String>(0)) else {
        return;
    };
    let mut remaining = Vec::new();
    for raw in rows {
        let Ok(raw) = raw else {
            // When another row cannot be read, keep files rather than risk
            // deleting an attachment that is still referenced.
            return;
        };
        let Ok(images) = parse_images(&raw) else {
            return;
        };
        remaining.extend(images);
    }
    for image in candidates {
        if !remaining.contains(image)
            && let Ok(path) = image_path(lib, image)
        {
            let _ = fs::remove_file(path);
        }
    }
}

pub fn save_with_images(
    lib: &Library,
    body: &str,
    images: &[PreparedImage],
    now: u64,
) -> Result<Note> {
    let body = validate_body(body, images.len())?;
    let db = lib.db()?;
    let note_id = id();
    let (written, stored) = write_prepared_images(lib, &format!("focus-note-{note_id}"), images)?;
    let note = Note {
        id: note_id,
        created_ms: now,
        body: body.to_owned(),
        images: stored,
    };
    let encoded = match serde_json::to_string(&note.images) {
        Ok(encoded) => encoded,
        Err(error) => {
            for path in written {
                let _ = fs::remove_file(path);
            }
            return Err(error.into());
        }
    };
    let inserted = db.execute(
        "INSERT INTO focus_notes(id,created_ms,body,images) VALUES(?,?,?,?)",
        params![note.id, note.created_ms, note.body, encoded],
    );
    if let Err(error) = inserted {
        for path in written {
            let _ = fs::remove_file(path);
        }
        return Err(error.into());
    }
    Ok(note)
}

/// Update an existing note in place while preserving its id, creation time and
/// ordering. `keep_images` must be existing paths owned by this note; newly
/// supplied images are appended. Removed images are pruned only after the row
/// commits, and newly written files are rolled back if the write fails.
pub fn update_with_images(
    lib: &Library,
    note_id: &str,
    body: &str,
    keep_images: &[String],
    new_images: &[PreparedImage],
) -> Result<Note> {
    let body = validate_body(body, keep_images.len() + new_images.len())?;
    let db = lib.db()?;
    let (created_ms, raw_images) = db
        .query_row(
            "SELECT created_ms, images FROM focus_notes WHERE id=?",
            [note_id],
            |row| Ok((row.get::<_, u64>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?
        .context("想法不存在或已删除")?;
    let existing = parse_images(&raw_images)?;
    let mut seen = std::collections::BTreeSet::new();
    for image in keep_images {
        validate_relative(image)?;
        ensure!(seen.insert(image.as_str()), "保留的图片不能重复");
        ensure!(
            existing.iter().any(|current| current == image),
            "只能保留这条想法原有的图片"
        );
    }
    let (written, added) = write_prepared_images(lib, &format!("focus-note-{}", id()), new_images)?;
    let mut images = keep_images.to_vec();
    images.extend(added);
    let encoded = match serde_json::to_string(&images) {
        Ok(encoded) => encoded,
        Err(error) => {
            for path in written {
                let _ = fs::remove_file(path);
            }
            return Err(error.into());
        }
    };
    let updated = db.execute(
        "UPDATE focus_notes SET body=?, images=? WHERE id=?",
        params![body, encoded, note_id],
    );
    match updated {
        Ok(1) => {}
        Ok(_) => {
            for path in written {
                let _ = fs::remove_file(path);
            }
            bail!("想法不存在或已删除");
        }
        Err(error) => {
            for path in written {
                let _ = fs::remove_file(path);
            }
            return Err(error.into());
        }
    }
    let removed: Vec<String> = existing
        .into_iter()
        .filter(|image| !keep_images.contains(image))
        .collect();
    remove_unreferenced_images(lib, &db, &removed);
    Ok(Note {
        id: note_id.to_owned(),
        created_ms,
        body: body.to_owned(),
        images,
    })
}

pub fn list(lib: &Library, limit: u32) -> Result<Vec<Note>> {
    let db = lib.db()?;
    let mut query = db.prepare(
        "SELECT id,created_ms,body,images FROM focus_notes ORDER BY created_ms DESC,rowid DESC LIMIT ?1",
    )?;
    let rows = query.query_map([limit], |row| {
        let raw: String = row.get(3)?;
        Ok(Note {
            id: row.get(0)?,
            created_ms: row.get(1)?,
            body: row.get(2)?,
            images: parse_images(&raw).unwrap_or_default(),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn delete(lib: &Library, note: &str) -> Result<()> {
    let db = lib.db()?;
    let owned = db
        .query_row("SELECT images FROM focus_notes WHERE id=?", [note], |row| {
            row.get::<_, String>(0)
        })
        .ok()
        .and_then(|raw| parse_images(&raw).ok())
        .unwrap_or_default();
    ensure!(
        db.execute("DELETE FROM focus_notes WHERE id=?", [note])? == 1,
        "想法已删除"
    );
    remove_unreferenced_images(lib, &db, &owned);
    Ok(())
}

/// Parse the JSON attachment list stored in a note row. Values must stay inside
/// the library `media/` directory; callers that only list rows may fall back to
/// an empty list instead of failing the whole view.
pub fn parse_images(raw: &str) -> Result<Vec<String>> {
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let images: Vec<String> = serde_json::from_str(raw).context("想法图片列表损坏")?;
    ensure!(images.len() <= MAX_IMAGES, "单条想法最多附加 4 张图片");
    for image in &images {
        validate_relative(image)?;
    }
    Ok(images)
}

/// Only library-relative `media/...` paths are accepted. Reject absolute paths,
/// drive prefixes, `.` and any `..` component so stored rows cannot escape.
pub fn validate_relative(stored: &str) -> Result<PathBuf> {
    ensure!(!stored.trim().is_empty(), "图片路径为空");
    let path = Path::new(stored);
    ensure!(!path.is_absolute(), "图片路径必须是资料库内的相对路径");
    let mut components = path.components();
    ensure!(
        matches!(components.next(), Some(Component::Normal(part)) if part == "media"),
        "图片路径必须位于资料库 media 目录"
    );
    let mut relative = PathBuf::from("media");
    for component in components {
        match component {
            Component::Normal(part) if !part.is_empty() => relative.push(part),
            _ => bail!("图片路径不能包含 .. 或绝对路径"),
        }
    }
    ensure!(relative != Path::new("media"), "图片路径无效");
    ensure!(
        relative
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                ["png", "jpg", "jpeg", "webp", "gif"]
                    .iter()
                    .any(|known| ext.eq_ignore_ascii_case(known))
            }),
        "不支持的图片格式"
    );
    Ok(relative)
}

/// Resolve a stored relative path to an existing file inside the library media
/// directory. Symlinks that resolve outside the library are rejected.
pub fn image_path(lib: &Library, stored: &str) -> Result<PathBuf> {
    let relative = validate_relative(stored)?;
    let media = lib.root.join("media");
    let media = media.canonicalize().context("资料库图片目录不可用")?;
    let full = lib.root.join(relative);
    let canonical = full
        .canonicalize()
        .with_context(|| format!("图片文件不存在：{stored}"))?;
    ensure!(
        canonical.starts_with(&media) && canonical.is_file(),
        "图片路径不在资料库内"
    );
    Ok(canonical)
}

/// Portable backups read files by absolute path. Convert relative note images
/// to verified absolute paths before the manifest mapper builds `media:N` refs.
pub fn absolutize_images(data: &mut BTreeMap<String, Vec<Row>>, root: &Path) -> Result<()> {
    let Some(rows) = data.get_mut("focus_notes") else {
        return Ok(());
    };
    // Text-only libraries may predate `media/`; only resolve the directory once
    // a note actually references an image.
    let mut media: Option<PathBuf> = None;
    for row in rows {
        let images = parse_images(&text(row, "images"))?;
        if images.is_empty() {
            row.insert("images".into(), json!("[]"));
            continue;
        }
        if media.is_none() {
            media = Some(root.join("media").canonicalize()?);
        }
        let media = media.as_deref().context("资料库图片目录不可用")?;
        let mut absolute = Vec::with_capacity(images.len());
        for image in images {
            let path = root
                .join(validate_relative(&image)?)
                .canonicalize()
                .with_context(|| format!("想法图片缺失：{image}"))?;
            ensure!(
                path.starts_with(media) && path.is_file(),
                "想法图片路径无效"
            );
            absolute.push(path.to_string_lossy().into_owned());
        }
        row.insert("images".into(), json!(serde_json::to_string(&absolute)?));
    }
    Ok(())
}

/// Restore/import produce absolute media paths. Store them relative to this
/// library so the same note keeps working after the library is moved.
pub fn relativize_images(data: &mut BTreeMap<String, Vec<Row>>, root: &Path) -> Result<()> {
    let Some(rows) = data.get_mut("focus_notes") else {
        return Ok(());
    };
    // Text-only libraries may predate `media/`; only resolve the directory once
    // a note actually references an image.
    let mut media: Option<PathBuf> = None;
    for row in rows {
        let raw = text(row, "images");
        let images: Vec<String> = if raw.trim().is_empty() {
            Vec::new()
        } else {
            serde_json::from_str(&raw).context("想法图片列表损坏")?
        };
        ensure!(images.len() <= MAX_IMAGES, "单条想法最多附加 4 张图片");
        if images.is_empty() {
            row.insert("images".into(), json!("[]"));
            continue;
        }
        if media.is_none() {
            media = Some(
                root.join("media")
                    .canonicalize()
                    .context("资料库图片目录不可用")?,
            );
        }
        let media = media.as_deref().context("资料库图片目录不可用")?;
        let mut relative = Vec::with_capacity(images.len());
        for image in images {
            let path = if Path::new(&image).is_absolute() {
                PathBuf::from(&image)
                    .canonicalize()
                    .with_context(|| format!("想法图片缺失：{image}"))?
            } else {
                root.join(validate_relative(&image)?)
                    .canonicalize()
                    .with_context(|| format!("想法图片缺失：{image}"))?
            };
            ensure!(
                path.starts_with(media) && path.is_file(),
                "想法图片路径无效"
            );
            // Both sides are canonical, so stripping the resolved `media`
            // directory is the only reliable base even when `root` or `media`
            // was reached through a symlink.
            let stripped = path
                .strip_prefix(media)
                .context("想法图片路径不在资料库内")?;
            let mut parts = vec!["media".to_owned()];
            for component in stripped.components() {
                match component {
                    Component::Normal(part) if !part.is_empty() => {
                        parts.push(part.to_string_lossy().into_owned());
                    }
                    _ => bail!("想法图片路径无效"),
                }
            }
            ensure!(parts.len() > 1, "想法图片路径无效");
            relative.push(parts.join("/"));
        }
        row.insert("images".into(), json!(serde_json::to_string(&relative)?));
    }
    Ok(())
}

/// Read the attachment list for backup mapping without resolving files.
pub(crate) fn images_for_map(row: &Row) -> Result<Vec<String>> {
    let raw = text(row, "images");
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let images: Vec<String> = serde_json::from_str(&raw).context("想法图片列表损坏")?;
    ensure!(images.len() <= MAX_IMAGES, "单条想法最多附加 4 张图片");
    for image in &images {
        ensure!(!image.trim().is_empty(), "想法图片路径无效");
    }
    Ok(images)
}

pub(crate) fn set_images(row: &mut Row, images: &[String]) -> Result<()> {
    row.insert("images".into(), json!(serde_json::to_string(images)?));
    Ok(())
}
