//! Focus-note image persistence, validation, cleanup and ZIP restore coverage.
use anyhow::{Context, Result, ensure};
use clarora_gpui::{backup, data, focus_notes};
use serde_json::{Value, json};
#[cfg(unix)]
use std::collections::BTreeMap;
use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
};

const T: u64 = 1_800_000_000_000;

fn encoded(width: u32, height: u32, rgba: [u8; 4], format: image::ImageFormat) -> Result<Vec<u8>> {
    let image = image::RgbaImage::from_pixel(width, height, image::Rgba(rgba));
    let image = if format == image::ImageFormat::Jpeg {
        image::DynamicImage::ImageRgb8(image::DynamicImage::ImageRgba8(image).into_rgb8())
    } else {
        image::DynamicImage::ImageRgba8(image)
    };
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, format)?;
    Ok(output.into_inner())
}

fn prepared(bytes: Vec<u8>) -> Result<focus_notes::PreparedImage> {
    focus_notes::PreparedImage::from_bytes(bytes)
}

fn stored_path(lib: &clarora_gpui::data::Library, note: &focus_notes::Note) -> Result<PathBuf> {
    focus_notes::image_path(lib, note.images.first().context("缺少想法图片")?)
}

fn insert_tampered(lib: &clarora_gpui::data::Library, image: &str) -> Result<()> {
    lib.db()?.execute(
        "INSERT INTO focus_notes(id,created_ms,body,images) VALUES('tampered',1,'',?)",
        [serde_json::to_string(&vec![image])?],
    )?;
    Ok(())
}

pub fn run(output: &Path, results: &mut Vec<Value>) -> Result<()> {
    let root = output.join(format!("focus-note-images-{}", data::id()));
    fs::create_dir_all(&root)?;
    let lib = clarora_gpui::data::Library::open(root.join("source"))?;
    let png = encoded(16, 12, [220, 40, 40, 255], image::ImageFormat::Png)?;
    let jpeg = encoded(14, 14, [40, 180, 90, 255], image::ImageFormat::Jpeg)?;
    let gif = encoded(12, 16, [40, 90, 220, 255], image::ImageFormat::Gif)?;
    let webp = encoded(18, 10, [220, 190, 40, 255], image::ImageFormat::WebP)?;

    // Pure-image notes need no text body and survive reopening the library.
    let pure = focus_notes::save_with_images(&lib, "   ", &[prepared(png.clone())?], T)?;
    ensure!(
        pure.body.is_empty() && pure.images.len() == 1 && pure.images[0].starts_with("media/"),
        "纯图片想法没有按相对路径保存"
    );
    ensure!(
        fs::read(stored_path(&lib, &pure)?)? == png,
        "纯图片想法的图片内容不一致"
    );
    ensure!(
        focus_notes::render_stored(&lib, &pure.images[0], Some(160)).is_ok(),
        "已保存图片无法生成缩略图"
    );
    ensure!(
        focus_notes::render_stored(&lib, &pure.images[0], None).is_ok(),
        "已保存图片无法打开大图预览"
    );
    ensure!(
        focus_notes::render_stored(&lib, "media/missing.png", None).is_err(),
        "缺失图片被当作可预览图片"
    );
    let reopened = clarora_gpui::data::Library::open(lib.root.clone())?;
    let reopened_notes = focus_notes::list(&reopened, 10)?;
    ensure!(
        reopened_notes.len() == 1
            && reopened_notes[0].body.is_empty()
            && reopened_notes[0].images == pure.images,
        "重开资料库后纯图片想法丢失"
    );
    results.push(json!({
        "workflow": "想法纯图片保存与重开读取",
        "passed": true,
        "images": pure.images,
    }));

    // Text plus four images in all supported formats; PNG/JPEG/WebP/GIF stay
    // in their original encoding and non-portable formats become PNG.
    let mixed = focus_notes::save_with_images(
        &lib,
        "  图文混排：四种图片格式  ",
        &[
            prepared(png.clone())?,
            prepared(jpeg.clone())?,
            prepared(gif.clone())?,
            prepared(webp.clone())?,
        ],
        T + 1,
    )?;
    ensure!(
        mixed.body == "图文混排：四种图片格式"
            && mixed.images.len() == 4
            && mixed.images[0].ends_with(".png")
            && mixed.images[1].ends_with(".jpg")
            && mixed.images[2].ends_with(".gif")
            && mixed.images[3].ends_with(".webp"),
        "图文想法的图片元数据错误：{:?}",
        mixed.images
    );
    ensure!(
        focus_notes::list(&lib, 10)?
            .iter()
            .find(|note| note.id == mixed.id)
            .is_some_and(|note| note.images.len() == 4),
        "图文混排想法读取不完整"
    );
    let too_many: Vec<_> = (0..5)
        .map(|_| prepared(png.clone()))
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        focus_notes::save_with_images(&lib, "五张图", &too_many, T + 2).is_err(),
        "超过 4 张图片的想法被接受"
    );
    ensure!(
        focus_notes::save_with_images(&lib, "  ", &[], T + 2).is_err(),
        "空文字空图片的想法被接受"
    );
    ensure!(
        prepared(b"not an image".to_vec()).is_err(),
        "非法图片格式被接受"
    );
    ensure!(prepared(Vec::new()).is_err(), "空图片文件被接受");
    ensure!(
        prepared(vec![0; focus_notes::MAX_IMAGE_BYTES as usize + 1]).is_err(),
        "超过 15 MB 的图片被接受"
    );
    results.push(json!({
        "workflow": "想法图文混排、多格式与超限拒绝",
        "passed": true,
        "formats": mixed.images,
    }));

    // Deleting a note removes only its own media files.
    let doomed = focus_notes::save_with_images(&lib, "待删除", &[prepared(png.clone())?], T + 3)?;
    let doomed_path = stored_path(&lib, &doomed)?;
    ensure!(doomed_path.is_file(), "删除前的想法图片不存在");
    focus_notes::delete(&lib, &doomed.id)?;
    ensure!(!doomed_path.exists(), "删除想法后本地图片仍然存在");
    ensure!(
        stored_path(&lib, &pure)?.is_file() && stored_path(&lib, &mixed)?.is_file(),
        "删除想法误删了其它想法的图片"
    );
    ensure!(
        clarora_gpui::local_cache::preview_unreferenced_video(
            &lib,
            &[],
            &clarora_gpui::process::cancel_token()
        )?
        .is_empty(),
        "孤儿缓存清理把想法图片列为可删除缓存"
    );
    results.push(json!({
        "workflow": "删除想法同步清理独有图片，孤儿缓存不扫描 media 想法图片",
        "passed": true,
    }));

    // ZIP backup carries the images and a new library restores usable relative
    // paths with identical bytes.
    let archive = root.join("library.zip");
    backup::export_local(&lib, &archive)?;
    let restored = clarora_gpui::data::Library::open(root.join("restored"))?;
    let imported = backup::import_local(&restored, &archive)?;
    ensure!(imported >= 2, "备份恢复没有导入想法");
    let restored_notes = focus_notes::list(&restored, 10)?;
    for expected in [&pure, &mixed] {
        let note = restored_notes
            .iter()
            .find(|note| note.id == expected.id)
            .with_context(|| format!("恢复后缺少想法：{}", expected.body))?;
        ensure!(
            note.body == expected.body
                && note.images.len() == expected.images.len()
                && note.images.iter().all(|image| image.starts_with("media/")),
            "恢复后想法元数据不一致：{:?}",
            note.images
        );
        for (index, image) in note.images.iter().enumerate() {
            ensure!(
                Path::new(image).extension() == Path::new(&expected.images[index]).extension(),
                "恢复后想法图片扩展名改变"
            );
            let path = focus_notes::image_path(&restored, image)?;
            let original = focus_notes::image_path(&lib, &expected.images[index])?;
            ensure!(
                fs::read(&path)? == fs::read(&original)?,
                "恢复后想法图片内容不一致：{image}"
            );
        }
    }
    ensure!(
        restored.db()?.query_row(
            "SELECT COUNT(*) FROM focus_notes WHERE images LIKE '%media/%'",
            [],
            |row| row.get::<_, i64>(0)
        )? == 2,
        "恢复后想法图片路径不是资料库相对路径"
    );
    results.push(json!({
        "workflow": "ZIP 备份导出与恢复保留想法图片",
        "passed": true,
        "archive": archive,
        "restored_notes": restored_notes.len(),
    }));

    // Old libraries without the images column open and migrate in place.
    let legacy_root = root.join("legacy");
    fs::create_dir_all(&legacy_root)?;
    {
        let db = rusqlite::Connection::open(legacy_root.join("clarora.db"))?;
        db.execute_batch(
            "CREATE TABLE focus_notes (id TEXT PRIMARY KEY, created_ms INTEGER NOT NULL, body TEXT NOT NULL);
             INSERT INTO focus_notes(id,created_ms,body) VALUES('old-note',1,'旧库想法');",
        )?;
    }
    let legacy = clarora_gpui::data::Library::open(legacy_root)?;
    let old = focus_notes::list(&legacy, 10)?;
    ensure!(
        old.len() == 1 && old[0].body == "旧库想法" && old[0].images.is_empty(),
        "旧资料库迁移后想法丢失或图片列异常"
    );
    ensure!(
        focus_notes::save_with_images(&legacy, "旧库新增图片", &[prepared(png.clone())?], T + 4)
            .is_ok(),
        "迁移后的旧资料库不能保存想法图片"
    );
    // A backup produced before focus-note images existed has rows without the
    // `images` field. Import must fill the default instead of rejecting it.
    let old_backup_source = clarora_gpui::data::Library::open(root.join("old-backup-source"))?;
    focus_notes::save(&old_backup_source, "旧备份中的想法", T + 5)?;
    let old_archive = root.join("old-backup.zip");
    backup::export_local(&old_backup_source, &old_archive)?;
    let downgraded = root.join("old-backup-downgraded.zip");
    {
        let mut zip = zip::ZipArchive::new(fs::File::open(&old_archive)?)?;
        let mut raw = String::new();
        use std::io::Read as _;
        zip.by_name("manifest.json")?.read_to_string(&mut raw)?;
        let mut manifest: Value = serde_json::from_str(&raw)?;
        for row in manifest["data"]["focus_notes"]
            .as_array_mut()
            .context("旧备份清单缺少想法表")?
        {
            row.as_object_mut()
                .context("旧备份想法行格式错误")?
                .remove("images");
        }
        let mut writer = zip::ZipWriter::new(fs::File::create(&downgraded)?);
        writer.start_file(
            "manifest.json",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )?;
        use std::io::Write as _;
        writer.write_all(serde_json::to_string(&manifest)?.as_bytes())?;
        writer.finish()?;
    }
    let old_restored = clarora_gpui::data::Library::open(root.join("old-backup-restored"))?;
    backup::import_local(&old_restored, &downgraded)?;
    let old_notes = focus_notes::list(&old_restored, 10)?;
    ensure!(
        old_notes.len() == 1
            && old_notes[0].body == "旧备份中的想法"
            && old_notes[0].images.is_empty(),
        "缺少 images 字段的旧备份无法合并"
    );
    results.push(json!({
        "workflow": "旧资料库缺少 images 列时平滑升级",
        "passed": true,
    }));

    // Backup restore/cloud sync relativize absolute media paths. A library root
    // reached through a symlink (e.g. `/tmp` → `/private/tmp`) must still yield
    // `media/...` paths because both sides are canonicalized.
    #[cfg(unix)]
    {
        let real_root = root.join("symlink-real");
        fs::create_dir_all(real_root.join("media"))?;
        let linked_image = real_root.join("media/linked.png");
        fs::write(&linked_image, &png)?;
        let linked_root = root.join("symlink-root");
        std::os::unix::fs::symlink(&real_root, &linked_root)?;
        let mut linked_data: BTreeMap<String, Vec<data::Row>> = BTreeMap::new();
        linked_data.insert(
            "focus_notes".into(),
            vec![serde_json::Map::from_iter([(
                "images".to_owned(),
                json!(serde_json::to_string(&[linked_image.to_string_lossy()])?),
            )])],
        );
        focus_notes::relativize_images(&mut linked_data, &linked_root)?;
        let linked_stored: Vec<String> = serde_json::from_str(
            linked_data["focus_notes"][0]["images"]
                .as_str()
                .context("符号链接资料库相对化后缺少 images 字段")?,
        )?;
        ensure!(
            linked_stored == ["media/linked.png"],
            "符号链接资料库相对化结果错误：{linked_stored:?}"
        );
        results.push(json!({
            "workflow": "符号链接资料库根目录下想法图片仍能相对化",
            "passed": true,
            "images": linked_stored,
        }));
    }

    // A text-only legacy database stored in a directory without `media/` must
    // import; only notes with images need the directory to exist.
    let text_source = clarora_gpui::data::Library::open(root.join("text-only-source"))?;
    focus_notes::save(&text_source, "纯文字旧库想法", T + 6)?;
    // Older libraries were created before image support and only ever had text.
    fs::remove_dir_all(text_source.root.join("media"))?;
    ensure!(
        !text_source.root.join("media").exists(),
        "纯文字资料库不应要求 media 目录存在"
    );
    let text_imported = clarora_gpui::data::Library::open(root.join("text-only-imported"))?;
    ensure!(
        backup::import_sqlite(&text_imported, &text_source.root.join("clarora.db"))? > 0,
        "纯文字旧库没有导入任何数据"
    );
    ensure!(
        focus_notes::list(&text_imported, 10)?
            .iter()
            .any(|note| note.body == "纯文字旧库想法" && note.images.is_empty()),
        "缺少 media 目录的纯文字旧库导入失败"
    );
    results.push(json!({
        "workflow": "无 media 目录的纯文字旧库可导入",
        "passed": true,
    }));

    // Stored paths are validated on read and before backups; traversal and
    // absolute paths are rejected instead of touching files outside media/.
    ensure!(
        focus_notes::image_path(&lib, "../secret.png").is_err(),
        "拒绝 ../secret.png 失败"
    );
    ensure!(
        focus_notes::image_path(&lib, "media/../../secret.png").is_err(),
        "拒绝 media/../../secret.png 失败"
    );
    let absolute = lib
        .root
        .join("media/secret.png")
        .to_string_lossy()
        .into_owned();
    ensure!(
        focus_notes::image_path(&lib, &absolute).is_err(),
        "绝对路径没有在读取时被拒绝"
    );
    insert_tampered(&lib, "../secret.png")?;
    ensure!(
        backup::export_local(&lib, &root.join("traversal.zip")).is_err(),
        "包含路径穿越的想法图片被备份"
    );
    lib.db()?
        .execute("DELETE FROM focus_notes WHERE id='tampered'", [])?;
    insert_tampered(&lib, &absolute)?;
    ensure!(
        backup::export_local(&lib, &root.join("absolute.zip")).is_err(),
        "包含绝对路径的想法图片被备份"
    );
    lib.db()?
        .execute("DELETE FROM focus_notes WHERE id='tampered'", [])?;
    results.push(json!({
        "workflow": "想法图片路径穿越与绝对路径安全拒绝",
        "passed": true,
    }));

    // Copying standardizes every stored format to PNG. A file that is already a
    // valid PNG keeps its exact bytes; JPEG/WebP/GIF are re-encoded.
    let clipboard_sizes = [(16u32, 12u32), (14, 14), (12, 16), (18, 10)];
    for (index, stored) in mixed.images.iter().enumerate() {
        let clipboard = focus_notes::clipboard_png(&lib, stored)?;
        ensure!(
            image::guess_format(&clipboard)? == image::ImageFormat::Png,
            "复制图片没有转换成 PNG：{stored}"
        );
        let decoded = image::load_from_memory(&clipboard)?;
        ensure!(
            (decoded.width(), decoded.height()) == clipboard_sizes[index],
            "复制图片尺寸改变：{stored} -> {}x{}",
            decoded.width(),
            decoded.height()
        );
        if stored.ends_with(".png") {
            ensure!(
                clipboard == fs::read(focus_notes::image_path(&lib, stored)?)?,
                "原本是 PNG 的图片没有被原样复用"
            );
        }
    }
    fs::write(lib.root.join("media/corrupt.png"), b"not a png")?;
    ensure!(
        focus_notes::clipboard_png(&lib, "../secret.png").is_err()
            && focus_notes::clipboard_png(&lib, "media/../../secret.png").is_err()
            && focus_notes::clipboard_png(&lib, &absolute).is_err()
            && focus_notes::clipboard_png(&lib, "media/missing.png").is_err()
            && focus_notes::clipboard_png(&lib, "media/corrupt.png").is_err(),
        "复制图片没有拒绝越界、缺失或损坏的图片"
    );
    results.push(json!({
        "workflow": "想法图片复制前统一为 PNG，越界/缺失/损坏路径安全拒绝",
        "passed": true,
        "formats": mixed.images,
    }));

    // The real system clipboard is only touched on macOS; the user's previous
    // clipboard is snapshotted and restored through a drop guard.
    #[cfg(target_os = "macos")]
    {
        let before = pasteboard::snapshot();
        let _restore = pasteboard::Restore(before.clone());
        ensure!(
            focus_notes::copy_image(&lib, "../secret.png").is_err()
                && focus_notes::copy_image(&lib, "media/../../secret.png").is_err()
                && focus_notes::copy_image(&lib, &absolute).is_err()
                && focus_notes::copy_image(&lib, "media/missing.png").is_err()
                && focus_notes::copy_image(&lib, "media/corrupt.png").is_err(),
            "复制图片没有在写入剪贴板前拒绝越界、缺失或损坏的图片"
        );
        ensure!(pasteboard::unchanged(&before), "失败的复制污染了原剪贴板");
        for (index, stored) in mixed.images.iter().enumerate() {
            let expected = focus_notes::clipboard_png(&lib, stored)?;
            focus_notes::copy_image(&lib, stored)?;
            let (width, height) = clipboard_sizes[index];
            pasteboard::require_png(&expected, stored, width, height)?;
        }
        results.push(json!({
            "workflow": "macOS 剪贴板往返：想法图片复制后可读回标准 PNG，并恢复测试前的剪贴板",
            "passed": true,
            "formats": mixed.images,
        }));
    }

    Ok(())
}

/// Snapshot and restore the macOS general pasteboard so clipboard tests never
/// leave the user's copied text or images behind.
#[cfg(target_os = "macos")]
mod pasteboard {
    use anyhow::{Context as _, Result, ensure};
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypePNG};
    use objc2_foundation::{NSData, NSString};

    pub(super) type Snapshot = Vec<(String, Vec<u8>)>;

    pub(super) fn snapshot() -> Snapshot {
        let board = NSPasteboard::generalPasteboard();
        let Some(types) = board.types() else {
            return Vec::new();
        };
        (0..types.count())
            .filter_map(|index| {
                let kind = types.objectAtIndex(index);
                let data = board.dataForType(&kind)?;
                Some((kind.to_string(), data.to_vec()))
            })
            .collect()
    }

    pub(super) fn png() -> Option<Vec<u8>> {
        let board = NSPasteboard::generalPasteboard();
        board
            .dataForType(unsafe { NSPasteboardTypePNG })
            .map(|data| data.to_vec())
    }

    /// Compare by type/value so a different pasteboard type ordering is not
    /// reported as a clipboard change.
    pub(super) fn unchanged(before: &Snapshot) -> bool {
        let mut before = before.clone();
        let mut current = snapshot();
        before.sort();
        current.sort();
        before == current
    }

    pub(super) struct Restore(pub(super) Snapshot);
    impl Drop for Restore {
        fn drop(&mut self) {
            let board = NSPasteboard::generalPasteboard();
            board.clearContents();
            for (kind, bytes) in &self.0 {
                let data =
                    unsafe { NSData::dataWithBytes_length(bytes.as_ptr().cast(), bytes.len()) };
                let kind = NSString::from_str(kind);
                board.setData_forType(Some(&data), &kind);
            }
        }
    }

    /// The app's own clipboard reader looks for the PNG pasteboard type first,
    /// so verifying it here matches what `clipboard_image` would read back.
    pub(super) fn require_png(
        expected: &[u8],
        stored: &str,
        width: u32,
        height: u32,
    ) -> Result<()> {
        let actual = png().with_context(|| format!("剪贴板中没有 PNG 数据：{stored}"))?;
        ensure!(actual == expected, "剪贴板图片与标准 PNG 不一致：{stored}");
        let decoded = image::load_from_memory(&actual)?;
        ensure!(
            (decoded.width(), decoded.height()) == (width, height),
            "剪贴板图片尺寸错误：{stored}"
        );
        Ok(())
    }
}
