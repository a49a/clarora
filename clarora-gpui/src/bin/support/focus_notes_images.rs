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

fn media_entries(lib: &clarora_gpui::data::Library) -> Result<Vec<String>> {
    let mut names: Vec<String> = fs::read_dir(lib.root.join("media"))?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    Ok(names)
}

fn same_notes(a: &[focus_notes::Note], b: &[focus_notes::Note]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(left, right)| {
            left.id == right.id
                && left.created_ms == right.created_ms
                && left.body == right.body
                && left.images == right.images
        })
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

    // Editing a saved note updates body and attachments in place, keeping the
    // original id/creation time, deleting only replaced files, and validating
    // the same limits and ownership rules as creation.
    let edit_lib = clarora_gpui::data::Library::open(root.join("edit-notes"))?;
    let original = focus_notes::save_with_images(
        &edit_lib,
        "  原始想法  ",
        &[prepared(png.clone())?, prepared(jpeg.clone())?],
        T + 20,
    )?;
    let text_edit = focus_notes::update_with_images(
        &edit_lib,
        &original.id,
        "  仅修改文字并保留图片  ",
        &original.images,
        &[],
    )?;
    ensure!(
        text_edit.id == original.id
            && text_edit.created_ms == original.created_ms
            && text_edit.body == "仅修改文字并保留图片"
            && text_edit.images == original.images,
        "修改文字改变了想法元数据或图片列表"
    );
    let old_png_path = focus_notes::image_path(&edit_lib, &original.images[0])?;
    let kept_jpeg_path = focus_notes::image_path(&edit_lib, &original.images[1])?;
    let edited = focus_notes::update_with_images(
        &edit_lib,
        &original.id,
        "  替换首图为新图片  ",
        &[original.images[1].clone()],
        &[prepared(gif.clone())?],
    )?;
    ensure!(
        edited.id == original.id
            && edited.created_ms == original.created_ms
            && edited.body == "替换首图为新图片"
            && edited.images.len() == 2
            && edited.images[0] == original.images[1]
            && edited.images[1].starts_with("media/")
            && edited.images[1].ends_with(".gif"),
        "修改图文想法的结果错误：{:?}",
        edited.images
    );
    ensure!(!old_png_path.exists(), "移除的旧图片仍留在 media 目录");
    ensure!(kept_jpeg_path.is_file(), "保留的原有图片被删除");
    let added_gif_path = focus_notes::image_path(&edit_lib, &edited.images[1])?;
    ensure!(
        fs::read(&added_gif_path)? == gif,
        "修改时新增的图片内容不一致"
    );
    ensure!(
        focus_notes::render_stored(&edit_lib, &edited.images[1], None).is_ok(),
        "修改后新增的图片无法预览"
    );
    let pure_image_edit =
        focus_notes::update_with_images(&edit_lib, &edited.id, "   ", &edited.images, &[])?;
    ensure!(
        pure_image_edit.body.is_empty() && pure_image_edit.images == edited.images,
        "保留图片时清空正文失败"
    );
    let reopened_edit = clarora_gpui::data::Library::open(edit_lib.root.clone())?;
    let reopened_note = focus_notes::list(&reopened_edit, 10)?
        .into_iter()
        .find(|note| note.id == edited.id)
        .context("重开资料库后找不到已修改的想法")?;
    ensure!(
        reopened_note.body == pure_image_edit.body
            && reopened_note.images == pure_image_edit.images
            && reopened_note.created_ms == original.created_ms,
        "重开资料库后修改后的想法不一致"
    );

    let other =
        focus_notes::save_with_images(&edit_lib, "另一条想法", &[prepared(png.clone())?], T + 21)?;
    let media_before = media_entries(&edit_lib)?;
    let notes_before = focus_notes::list(&edit_lib, 10)?;
    let too_many: Vec<_> = (0..4)
        .map(|_| prepared(png.clone()))
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        focus_notes::update_with_images(&edit_lib, &edited.id, "  ", &[], &[]).is_err(),
        "修改后变成空文字空图片的想法被接受"
    );
    ensure!(
        focus_notes::update_with_images(
            &edit_lib,
            &edited.id,
            &"长".repeat(focus_notes::MAX_CHARS + 1),
            &edited.images,
            &[],
        )
        .is_err(),
        "修改后超过字数限制的想法被接受"
    );
    ensure!(
        focus_notes::update_with_images(
            &edit_lib,
            &edited.id,
            "超过图片上限",
            &edited.images,
            &too_many
        )
        .is_err(),
        "修改后超过 4 张图片的想法被接受"
    );
    ensure!(
        focus_notes::update_with_images(
            &edit_lib,
            &edited.id,
            "重复保留图片",
            &[edited.images[0].clone(), edited.images[0].clone()],
            &[],
        )
        .is_err(),
        "修改时重复保留同一张图片被接受"
    );
    ensure!(
        focus_notes::update_with_images(
            &edit_lib,
            &edited.id,
            "引用其它想法图片",
            &[other.images[0].clone()],
            &[],
        )
        .is_err(),
        "修改时引用其它想法的图片被接受"
    );
    ensure!(
        focus_notes::update_with_images(
            &edit_lib,
            &edited.id,
            "越界图片路径",
            &["../secret.png".into()],
            &[],
        )
        .is_err(),
        "修改时接受越界图片路径"
    );
    ensure!(
        focus_notes::update_with_images(&edit_lib, "missing-note", "不存在", &[], &[]).is_err(),
        "修改不存在的想法被接受"
    );
    ensure!(
        same_notes(&focus_notes::list(&edit_lib, 10)?, &notes_before),
        "失败的修改污染了想法记录"
    );
    ensure!(
        media_entries(&edit_lib)? == media_before,
        "失败的修改留下了隔离的图片文件"
    );

    // Clearing all attachments removes this note's files; a file still shared
    // by another note is kept until the last reference disappears.
    let shared = focus_notes::save_with_images(
        &edit_lib,
        "共享图片的想法",
        &[prepared(webp.clone())?],
        T + 22,
    )?;
    let shared_path = focus_notes::image_path(&edit_lib, &shared.images[0])?;
    edit_lib.db()?.execute(
        "INSERT INTO focus_notes(id,created_ms,body,images) VALUES('duplicate-ref',?,?,?)",
        rusqlite::params![
            T + 23,
            "共享图片的旧记录",
            serde_json::to_string(&[shared.images[0].clone()])?
        ],
    )?;
    let cleared =
        focus_notes::update_with_images(&edit_lib, &shared.id, "已移除共享图片", &[], &[])?;
    ensure!(
        cleared.images.is_empty()
            && cleared.body == "已移除共享图片"
            && added_gif_path.is_file()
            && kept_jpeg_path.is_file()
            && shared_path.is_file(),
        "移除想法图片时误删了仍被其它想法引用或无关的图片"
    );
    let remaining_cleared =
        focus_notes::update_with_images(&edit_lib, &edited.id, "彻底清空图片", &[], &[])?;
    ensure!(
        remaining_cleared.images.is_empty()
            && !added_gif_path.exists()
            && !kept_jpeg_path.exists()
            && focus_notes::image_path(&edit_lib, &other.images[0])?.is_file(),
        "清空想法图片时没有只删除自己的文件"
    );
    focus_notes::delete(&edit_lib, "duplicate-ref")?;
    ensure!(
        !shared_path.exists(),
        "最后一条引用删除后共享图片文件仍残留"
    );
    results.push(json!({
        "workflow": "想法可编辑：保留元数据、增删图片、失败回滚与共享引用清理",
        "passed": true,
    }));

    // A SQL UPDATE failure after new images were written must remove those new
    // files and leave the original row and image untouched.
    let rollback_lib = clarora_gpui::data::Library::open(root.join("edit-rollback"))?;
    let rollback_note = focus_notes::save_with_images(
        &rollback_lib,
        "回滚前的想法",
        &[prepared(png.clone())?],
        T + 30,
    )?;
    let rollback_image = stored_path(&rollback_lib, &rollback_note)?;
    let rollback_media = media_entries(&rollback_lib)?;
    let rollback_notes = focus_notes::list(&rollback_lib, 10)?;
    rollback_lib.db()?.execute_batch(
        "CREATE TRIGGER reject_focus_note_update BEFORE UPDATE ON focus_notes \
         BEGIN SELECT RAISE(ABORT, 'forced update failure'); END;",
    )?;
    ensure!(
        focus_notes::update_with_images(
            &rollback_lib,
            &rollback_note.id,
            "应被回滚的修改",
            &rollback_note.images,
            &[prepared(jpeg.clone())?],
        )
        .is_err(),
        "SQL UPDATE 失败时应返回错误"
    );
    ensure!(
        same_notes(&focus_notes::list(&rollback_lib, 10)?, &rollback_notes)
            && media_entries(&rollback_lib)? == rollback_media
            && rollback_image.is_file(),
        "SQL UPDATE 失败后未清理新图片或破坏了原记录"
    );
    rollback_lib
        .db()?
        .execute_batch("DROP TRIGGER reject_focus_note_update;")?;
    let retried = focus_notes::update_with_images(
        &rollback_lib,
        &rollback_note.id,
        "回滚后可重试",
        &rollback_note.images,
        &[prepared(jpeg)?],
    )?;
    ensure!(
        retried.body == "回滚后可重试"
            && retried.images.len() == 2
            && retried.images[0] == rollback_note.images[0],
        "回滚后重试修改失败"
    );
    results.push(json!({
        "workflow": "想法编辑写入新图后 SQL 失败回滚，重试成功",
        "passed": true,
    }));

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
