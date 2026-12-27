//! Local ZIP backup format and entry mapping.
use super::attachments::{
    MAX_ATTACHMENT_BYTES, StagedAttachment, attachment_stamps, check_attachments, copy_cancellable,
};
use super::check_cancel;
use super::manifest::{Manifest, collect_cancellable, map_manifest, validate};
use super::restore::finish_restore;
use super::{BackupScope, MediaPolicy};
use crate::data::{Library, id};
use crate::process::Cancel;
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const MAX_LEARNING_SKILLS_BYTES: u64 = 8 * 1024 * 1024;

pub fn export_local(lib: &Library, path: &Path) -> Result<()> {
    export_local_cancellable(lib, path, &crate::process::cancel_token())
}
pub fn export_local_cancellable(lib: &Library, path: &Path, cancel: &Cancel) -> Result<()> {
    export_local_scope(lib, path, BackupScope::Full, cancel)
}
pub fn export_local_scope(
    lib: &Library,
    path: &Path,
    scope: BackupScope,
    cancel: &Cancel,
) -> Result<()> {
    let (mut manifest, files) = collect_cancellable(lib, cancel, MediaPolicy::from(scope))?;
    let sidecars: Vec<(String, PathBuf)> = files
        .iter()
        .filter_map(|(reference, path)| {
            crate::video_source::Origin::sidecar_path(path)
                .filter(|sidecar| sidecar.is_file())
                .map(|sidecar| (reference.clone(), sidecar))
        })
        .collect();
    let stamps = attachment_stamps(&files)?;
    let temp = path.with_file_name(format!(
        ".{}-{}.part",
        path.file_name()
            .context("备份文件名无效")?
            .to_string_lossy(),
        id()
    ));
    let result = (|| {
        let mut zip = zip::ZipWriter::new(
            fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&temp)?,
        );
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (reference, file) in files {
            check_cancel(cancel)?;
            let name = format!(
                "media/{}.{}",
                reference.trim_start_matches("media:"),
                file.extension().and_then(|s| s.to_str()).unwrap_or("bin")
            );
            manifest.files.insert(reference.clone(), name.clone());
            zip.start_file(name, options)?;
            copy_cancellable(fs::File::open(file)?, &mut zip, cancel)?;
        }
        check_cancel(cancel)?;
        let mut sidecar_index = 0usize;
        for (reference, sidecar) in sidecars {
            check_cancel(cancel)?;
            let name = format!("media/sidecar-{sidecar_index}.json");
            sidecar_index += 1;
            zip.start_file(name.clone(), options)?;
            copy_cancellable(fs::File::open(sidecar)?, &mut zip, cancel)?;
            manifest.sidecars.insert(reference, name);
        }
        for (reference, origin) in manifest.origins.clone() {
            check_cancel(cancel)?;
            let name = format!("media/sidecar-{sidecar_index}.json");
            sidecar_index += 1;
            zip.start_file(name.clone(), options)?;
            zip.write_all(&serde_json::to_vec(
                &serde_json::json!({"version":1,"origin":origin}),
            )?)?;
            manifest
                .sidecars
                .insert(format!("source:{reference}"), name);
        }
        let skills_path = lib.root.join(crate::learning_skills::FILE_NAME);
        if skills_path.is_file() {
            check_cancel(cancel)?;
            let size = fs::metadata(&skills_path)?.len();
            ensure!(
                size <= MAX_LEARNING_SKILLS_BYTES,
                "learning-skills.md 超过 8 MiB，无法打包备份"
            );
            zip.start_file(crate::learning_skills::FILE_NAME, options)?;
            copy_cancellable(fs::File::open(&skills_path)?, &mut zip, cancel)?;
        }
        zip.start_file("manifest.json", options)?;
        let manifest_json = serde_json::to_string(&manifest)?;
        zip.write_all(manifest_json.as_bytes())?;
        zip.finish()?.sync_all()?;
        check_attachments(&stamps, cancel)?;
        fs::rename(&temp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
fn restore_archive_sidecar(
    zip: &mut zip::ZipArchive<fs::File>,
    name: Option<&String>,
    target: &Path,
    expected_source: Option<&str>,
    allow_existing: bool,
) -> Result<Option<PathBuf>> {
    let Some(name) = name else {
        return Ok(None);
    };
    ensure!(
        regex::Regex::new(r"^media/sidecar-[0-9]+\.json$")?.is_match(name),
        "备份旁车路径无效"
    );
    if target.exists() && !allow_existing {
        return Ok(None);
    }
    let sidecar = crate::video_source::Origin::sidecar_path(target).context("备份旁车目标无效")?;
    if sidecar.exists() {
        return Ok(None);
    }
    let mut entry = zip.by_name(name)?;
    let mut limited = std::io::Read::take(&mut entry, 1024 * 1024 + 1);
    let mut bytes = Vec::new();
    limited.read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 1024 * 1024, "备份旁车过大");
    let value: serde_json::Value = serde_json::from_slice(&bytes).context("备份旁车内容无效")?;
    ensure!(
        value.get("version").and_then(serde_json::Value::as_u64) == Some(1),
        "备份旁车内容无效"
    );
    let origin: crate::video_source::Origin =
        serde_json::from_value(value.get("origin").cloned().context("备份旁车缺少来源")?)
            .context("备份旁车来源无效")?;
    origin.validate().context("备份旁车来源无效")?;
    if let Some(expected) = expected_source {
        ensure!(origin.source_key() == expected, "备份旁车来源与引用不匹配");
    }
    if let Some(parent) = sidecar.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&sidecar, bytes)?;
    Ok(Some(sidecar))
}

pub fn import_local(lib: &Library, path: &Path) -> Result<usize> {
    import_local_cancellable(lib, path, &crate::process::cancel_token())
}
pub fn import_local_cancellable(lib: &Library, path: &Path, cancel: &Cancel) -> Result<usize> {
    check_cancel(cancel)?;
    let mut zip = zip::ZipArchive::new(fs::File::open(path)?)?;
    let mut total = 0u64;
    let mut names = std::collections::BTreeSet::new();
    for index in 0..zip.len() {
        let entry = zip.by_index(index)?;
        let name = entry.name()?.to_string();
        ensure!(names.insert(name.clone()), "备份包含重复条目：{name}");
        ensure!(
            !name.starts_with('/') && !name.split('/').any(|part| part == ".."),
            "备份条目路径无效：{name}"
        );
        total = total.saturating_add(entry.size());
        ensure!(total <= 2 * 1024 * 1024 * 1024, "备份解压总量超过 2 GiB");
    }
    let mut raw = String::new();
    let entry = zip.by_name("manifest.json")?;
    ensure!(entry.size() <= 64 * 1024 * 1024, "备份清单过大");
    entry.take(64 * 1024 * 1024 + 1).read_to_string(&mut raw)?;
    check_cancel(cancel)?;
    let decoded: serde_json::Value = serde_json::from_str(&raw)?;
    crate::backup::compat::require_local_manifest(&decoded)?;
    let mut manifest: Manifest = match crate::backup::compat::classify(&decoded) {
        crate::backup::compat::WireFormat::LocalManifestV3 => {
            let v3: crate::backup::compat::ManifestV3 = serde_json::from_value(decoded)?;
            crate::backup::compat::downgrade_v3(v3)?
        }
        _ => serde_json::from_value(decoded)?,
    };
    validate(&mut manifest)?;
    crate::backup::compat::validate_attachment_index(&manifest)?;
    let stage = lib.root.join("media").join(format!("restored-{}", id()));
    fs::create_dir_all(&stage)?;
    let mut restored_sidecars: Vec<PathBuf> = Vec::new();
    let mut adopted: Vec<PathBuf> = Vec::new();
    let result = (|| {
        let mut mapped: HashMap<String, String> = HashMap::new();
        let files = manifest.files.clone();
        let sources = manifest.sources.clone();
        let sidecars = manifest.sidecars.clone();
        map_manifest(&mut manifest, |reference| {
            check_cancel(cancel)?;
            if let Some(url) = sources.get(reference) {
                let path =
                    crate::video_source::Origin::parse_url(url)?.resolve_restore_path(lib)?;
                return Ok(path.to_string_lossy().into_owned());
            }
            let key = files.get(reference).context("备份缺少附件引用")?;
            if let Some(path) = mapped.get(key) {
                return Ok(path.clone());
            }
            ensure!(
                regex::Regex::new(r"^media/[0-9]+\.[A-Za-z0-9]{1,15}$")?.is_match(key),
                "备份附件路径无效"
            );
            let target = stage.join(Path::new(key).file_name().context("附件名称无效")?);
            let entry = zip.by_name(key)?;
            let size = entry.size();
            ensure!(size < MAX_ATTACHMENT_BYTES, "附件过大");
            let mut output = StagedAttachment::new(&target, None)?;
            output.copy(entry, cancel)?;
            output.finish(&target, Some(size), cancel)?;
            if let Some(sidecar) =
                restore_archive_sidecar(&mut zip, sidecars.get(reference), &target, None, true)?
            {
                restored_sidecars.push(sidecar.clone());
                adopted.push(sidecar);
            }
            adopted.push(target.clone());
            let path = target.to_string_lossy().into_owned();
            mapped.insert(key.clone(), path.clone());
            Ok(path)
        })?;
        let book_files = crate::backup::restore::prepare_book_files(lib, &manifest, cancel)?;
        adopted.extend(book_files.clone());
        let staged_skills = match zip.by_name(crate::learning_skills::FILE_NAME) {
            Ok(entry) => {
                check_cancel(cancel)?;
                ensure!(
                    entry.size() <= MAX_LEARNING_SKILLS_BYTES,
                    "备份中的 learning-skills.md 超过 8 MiB"
                );
                let mut raw_skills = String::new();
                entry
                    .take(MAX_LEARNING_SKILLS_BYTES + 1)
                    .read_to_string(&mut raw_skills)
                    .context("备份中的 learning-skills.md 编码无效")?;
                ensure!(
                    (raw_skills.len() as u64) <= MAX_LEARNING_SKILLS_BYTES,
                    "备份中的 learning-skills.md 超过 8 MiB"
                );
                let staged_dir = stage.join("skills");
                fs::create_dir_all(&staged_dir)?;
                let staged_file = staged_dir.join(crate::learning_skills::FILE_NAME);
                fs::write(&staged_file, &raw_skills)?;
                crate::learning_skills::SkillBook::load(&staged_dir)
                    .context("备份中的 learning-skills.md 格式无效")?;
                Some(staged_file)
            }
            Err(zip::result::ZipError::FileNotFound) => None,
            Err(error) => return Err(error.into()),
        };
        let mut changes: Vec<crate::backup::local_commit::FileChange> = adopted
            .iter()
            .map(|path| crate::backup::local_commit::FileChange {
                kind: crate::backup::local_commit::Kind::Adopt,
                target: path.clone(),
                staged: None,
                had_target: false,
            })
            .collect();
        if let Some(staged_file) = staged_skills {
            let skills_target = lib.root.join(crate::learning_skills::FILE_NAME);
            let kind = if skills_target.exists() {
                let local_raw = fs::read_to_string(&skills_target)
                    .context("无法读取现有 learning-skills.md 进行合并")?;
                let incoming_raw = fs::read_to_string(&staged_file)
                    .context("无法读取备份中的 learning-skills.md")?;
                let merged_raw =
                    crate::learning_skills::SkillBook::merge_markdown(&local_raw, &incoming_raw)
                        .context("合并 learning-skills.md 失败")?;
                fs::write(&staged_file, merged_raw)?;
                crate::backup::local_commit::Kind::Replace
            } else {
                crate::backup::local_commit::Kind::Create
            };
            changes.push(crate::backup::local_commit::FileChange {
                kind,
                target: PathBuf::from(crate::learning_skills::FILE_NAME),
                staged: Some(staged_file),
                had_target: false,
            });
        }
        if changes.is_empty() {
            finish_restore(lib, &mut manifest, &stage, cancel)
        } else {
            let mut imported = 0usize;
            let committed = crate::backup::local_commit::commit(&lib.root, changes, |tx| {
                imported = crate::backup::restore::finish_restore_with_tx(
                    lib,
                    &mut manifest,
                    &stage,
                    cancel,
                    tx,
                )?;
                Ok(())
            });
            if let Err(error) = committed {
                for path in &book_files {
                    let _ = fs::remove_file(path);
                }
                return Err(error);
            }
            crate::backup::restore::prune_restore_stage(lib, &stage);
            Ok(imported)
        }
    })();
    if result.is_err() {
        for sidecar in restored_sidecars {
            let _ = fs::remove_file(sidecar);
        }
        let _ = fs::remove_dir_all(&stage);
    }
    result
}
