//! Verified materialization and guarded, atomic application of a merged sync view.
use super::super::attachments::{StagedAttachment, materialize_chunks};
use super::*;

fn download_file(session: &Session<'_>, file: &Attachment, target: &Path) -> Result<()> {
    let prefix = format!("{}/objects/", session.prefix());
    materialize_chunks(file, target, session.cancel, |chunk| {
        ensure!(
            chunk.key.starts_with(&prefix)
                && chunk.key.ends_with(&chunk.sha256)
                && chunk.length > 0
                && chunk.length <= cloud::CHUNK_BYTES
                && !chunk.key.split('/').any(|s| s == ".." || s == "."),
            "同步附件路径无效"
        );
        let (bytes, _) = session
            .objects
            .get(&chunk.key)?
            .context("同步附件分块缺失")?;
        Ok(bytes)
    })
}

pub(super) fn prepare(
    session: &Session<'_>,
    state: &Envelope,
    local: &Local,
    root: &Path,
) -> Result<(Prepared, BTreeMap<String, String>)> {
    let (snapshot, refs) = snapshot(state)?;
    let reverse = refs
        .iter()
        .map(|(stable, reference)| (reference.clone(), stable.clone()))
        .collect::<BTreeMap<_, _>>();
    let mut paths = BTreeMap::new();
    for (reference, file) in &snapshot.attachments {
        let stable = &reverse[reference];
        let path = if let Some(path) = local.paths.get(stable) {
            path.clone()
        } else {
            let path = root.join(format!(
                "{}.{}",
                reference.trim_start_matches("media:"),
                file.extension
            ));
            download_file(session, file, &path)?;
            path
        };
        paths.insert(reference.clone(), path);
    }
    let stamps = attachment_stamps(&paths)?;
    Ok((
        Prepared {
            snapshot,
            paths,
            stamps,
        },
        refs,
    ))
}

fn alias_target(aliases: &BTreeMap<String, String>, start: &str) -> String {
    let mut current = start.to_owned();
    for _ in 0..16 {
        match aliases.get(&current) {
            Some(next) if *next != current => current = next.clone(),
            _ => break,
        }
    }
    current
}

fn rebind(manifest: &mut Manifest, cancel: &Cancel) -> Result<()> {
    let Some(library) = &mut manifest.library else {
        return Ok(());
    };
    let mut contexts = HashMap::new();
    for binding in &mut library.contexts {
        check_cancel(cancel)?;
        let material = if let Some(cue) = binding.cue {
            let subtitle = library
                .subtitles
                .iter()
                .find(|s| s.video == binding.path)
                .context("同步材料缺少字幕")?;
            let cues = crate::subtitles::parse(&fs::read_to_string(&subtitle.subtitle)?);
            crate::video_qa::build(
                Path::new(&binding.path),
                &cues,
                if cue < 0 {
                    crate::video_qa::Scope::All
                } else {
                    crate::video_qa::Scope::Cue(cue as usize)
                },
                0.,
                "",
            )?
            .key
        } else {
            binding.path.clone()
        };
        let context = material_context(&binding.page, &material);
        contexts.insert(binding.context.clone(), context.clone());
        binding.context = context;
    }
    fix_chat_contexts(&mut manifest.data, &contexts)?;
    Ok(())
}

fn copy_verified(
    source: &Path,
    target: &Path,
    file: &Attachment,
    cancel: &Cancel,
    created: &mut Vec<PathBuf>,
) -> Result<()> {
    if target.is_file() {
        ensure!(
            file_hash(target, cancel)? == file.sha256,
            "本机同步附件校验失败，未覆盖现有文件"
        );
        return Ok(());
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut output = StagedAttachment::new(target, Some(&file.sha256))?;
    output.copy(fs::File::open(source)?, cancel)?;
    output.finish(target, Some(file.length), cancel)?;
    created.push(target.into());
    Ok(())
}

pub(super) fn run(
    lib: &Library,
    scope: &str,
    local: &Local,
    state: &Envelope,
    prepared: &Prepared,
    refs: &BTreeMap<String, String>,
    cancel: &Cancel,
) -> Result<(usize, usize)> {
    let mut db = lib.db()?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    ensure!(
        clock(&tx)?.2 == local.sequence && fingerprint(lib)? == local.fingerprint,
        "SYNC_LOCAL_CHANGED: 本机资料在同步期间已更新，正在重新整理"
    );
    check_attachments(&local.prepared.stamps, cancel)?;
    tx.execute(
        "UPDATE cloud_sync_identity SET applying=1 WHERE singleton=1",
        [],
    )?;
    tx.execute_batch("PRAGMA defer_foreign_keys=ON;")?;
    let mut created = vec![];
    let mut moved = vec![];
    let mut sidecar_snapshot: Option<Vec<(PathBuf, Option<Vec<u8>>)>> = None;
    let mut progress_id_map = BTreeMap::new();
    let outcome = (|| -> Result<(usize, usize)> {
        let mut manifest = prepared.snapshot.manifest.clone();
        let (video_id_map, video_ref_map) = manifest
            .library
            .as_mut()
            .and_then(|library| library.videos.as_mut())
            .map(|collection| collection.merge_duplicate_sources_in_memory_preserving_protected())
            .unwrap_or_default();
        progress_id_map = video_id_map;
        {
            let mut sidecar_paths = Vec::new();
            if let Some(collection) = manifest.library.as_ref().and_then(|l| l.videos.as_ref()) {
                for video in &collection.items {
                    sidecar_paths.push(video.path.clone());
                    if let Some(series) = &video.series {
                        sidecar_paths
                            .extend(series.parts.iter().filter_map(|part| part.path.clone()));
                    }
                    if let Some(origin) = &video.origin {
                        sidecar_paths.extend(origin.restore_path(lib).ok());
                        sidecar_paths.extend(origin.pending_restore_path(lib).ok());
                        sidecar_paths.extend(origin.cached_copy(lib));
                    }
                }
            }
            sidecar_paths.extend(local.source_paths.values().cloned());
            sidecar_paths.extend(local.paths.values().cloned());
            sidecar_snapshot = Some(crate::video_source::sidecar_backup(&sidecar_paths)?);
        }
        let mut mapping = HashMap::new();
        let reverse = refs
            .iter()
            .map(|(s, r)| (r.clone(), s.clone()))
            .collect::<BTreeMap<_, _>>();
        let live_books = manifest
            .library
            .as_ref()
            .map(|l| {
                l.books
                    .iter()
                    .map(|b| b.path.clone())
                    .collect::<BTreeSet<_>>()
            })
            .unwrap_or_default();
        let mut duplicate_objects: BTreeMap<(String, String), usize> = BTreeMap::new();
        for file in prepared.snapshot.attachments.values() {
            *duplicate_objects
                .entry((file.sha256.clone(), file.extension.clone()))
                .or_default() += 1;
        }
        for (reference, file) in &prepared.snapshot.attachments {
            let stable = &reverse[reference];
            let source = &prepared.paths[reference];
            let target = if live_books.contains(reference) {
                let book = manifest
                    .library
                    .as_ref()
                    .unwrap()
                    .books
                    .iter()
                    .find(|b| &b.path == reference)
                    .context("书籍映射无效")?;
                let name = format!(
                    "{}-{}.{}",
                    crate::ebook::display_name(Path::new(&book.name)),
                    &file.sha256[..16],
                    file.extension
                );
                let candidate = lib.root.join("pdf").join(name);
                if let Some(existing) = local.paths.get(stable).filter(|p| {
                    p.parent() == Some(lib.root.join("pdf").as_path())
                        && crate::ebook::display_name(p)
                            == crate::ebook::display_name(Path::new(&book.name))
                }) {
                    existing.clone()
                } else {
                    candidate
                }
            } else if let Some(existing) = local
                .paths
                .get(stable)
                .filter(|p| p.parent() != Some(lib.root.join("pdf").as_path()))
            {
                existing.clone()
            } else {
                // Different favorites can legitimately share bytes; keep their
                // local targets distinct by the stable reference identity.
                let name = if duplicate_objects
                    .get(&(file.sha256.clone(), file.extension.clone()))
                    .copied()
                    .unwrap_or(1)
                    > 1
                {
                    format!(
                        "{}-{}.{}",
                        &file.sha256[..16],
                        &hash(stable)[..8],
                        file.extension
                    )
                } else {
                    format!("{}.{}", file.sha256, file.extension)
                };
                lib.root.join("media/cloud").join(name)
            };
            copy_verified(source, &target, file, cancel, &mut created)?;
            mapping.insert(reference.clone(), target.to_string_lossy().into_owned());
        }
        let desired_book_paths = live_books
            .iter()
            .filter_map(|r| mapping.get(r))
            .cloned()
            .collect::<BTreeSet<_>>();
        for (reference, file) in &local.prepared.snapshot.attachments {
            let stable = blob(file);
            let source = &local.prepared.paths[reference];
            if source.parent() == Some(lib.root.join("pdf").as_path())
                && !desired_book_paths.contains(&source.to_string_lossy().into_owned())
            {
                let key = entity_key("book", &json!(stable));
                if state.records.contains_key(&key) {
                    let trash = lib
                        .root
                        .join("sync-trash")
                        .join(id())
                        .join(source.file_name().context("书籍文件名无效")?);
                    fs::create_dir_all(trash.parent().unwrap())?;
                    fs::rename(source, &trash)?;
                    moved.push((source.clone(), trash));
                }
            }
        }
        let sources = manifest.sources.clone();
        let resolve_reference = |reference: &str| -> Result<String> {
            if let Some(url) = sources.get(reference) {
                if let Some(path) = local.source_paths.get(reference)
                    && path.is_file()
                    && std::fs::metadata(path).is_ok_and(|metadata| metadata.len() > 0)
                    && crate::video_source::Origin::parse_url(url).is_ok_and(|expected| {
                        crate::video_source::media_matches_origin(path, &expected)
                    })
                {
                    return Ok(path.to_string_lossy().into_owned());
                }
                return Ok(crate::video_source::Origin::parse_url(url)?
                    .resolve_restore_path(lib)?
                    .to_string_lossy()
                    .into_owned());
            }
            mapping.get(reference).cloned().context("同步附件缺失")
        };
        map_manifest(&mut manifest, |reference| {
            let target = video_ref_map
                .get(reference)
                .map(String::as_str)
                .unwrap_or(reference);
            resolve_reference(target)
        })?;
        if !video_ref_map.is_empty() {
            // Clip payloads still carry the losing reference; resolve it all
            // the way to the final on-disk path before writing local rows.
            let mut clip_mapping = HashMap::new();
            for (old, keeper) in &video_ref_map {
                if let Ok(path) = resolve_reference(keeper) {
                    clip_mapping.insert(old.clone(), path);
                }
            }
            crate::clip_marks::map_sources(&mut manifest.data, &clip_mapping)?;
        }
        {
            let old_selected = crate::video_library::Collection::from_settings(
                &crate::video_library::Collection::saved_settings(&tx)?,
            )?
            .and_then(|c| c.selected);
            let library = manifest.library.as_mut().unwrap();
            let collection = library.videos.get_or_insert_with(Default::default);
            let selected = old_selected
                .map(|id| {
                    let mapped = progress_id_map.get(&id).cloned().unwrap_or(id);
                    alias_target(&state.aliases, &mapped)
                })
                .filter(|id| collection.items.iter().any(|v| &v.id == id));
            collection.selected = selected;
            // Rebind Q&A/subtitle material must see the source identity, not a
            // path-derived identity that is about to be replaced by a sidecar.
            crate::video_source::stamp_library(collection, lib);
            // A reused cache sidecar may know a credential requirement that the
            // synced collection origin lacks; never let a later light export
            // drop a file that actually needs credentials.
            for video in &mut collection.items {
                if let Some(origin) = &mut video.origin
                    && crate::video_source::Origin::read_sidecar(&video.path).is_some_and(
                        |existing| {
                            existing.source_key() == origin.source_key()
                                && existing.requires_credentials
                        },
                    )
                {
                    origin.requires_credentials = true;
                }
            }
        }
        rebind(&mut manifest, cancel)?;
        let existing_words = local.prepared.snapshot.manifest.data["words"]
            .iter()
            .map(|r| (text(r, "word"), r.get("id").cloned().unwrap_or(Value::Null)))
            .collect::<BTreeMap<_, _>>();
        for spec in TABLES.iter().rev() {
            let table = spec.name;
            check_cancel(cancel)?;
            tx.execute(&format!("DELETE FROM {table}"), [])?;
        }
        let mut word_ids = BTreeMap::new();
        for row in manifest.data.get_mut("words").unwrap() {
            let temporary = text(row, "id");
            let word = text(row, "word");
            if let Some(id) = existing_words.get(&word) {
                row.insert("id".into(), id.clone());
            } else {
                row.remove("id");
            }
            insert(&tx, "words", row, false)?;
            let id: String = tx.query_row(
                "SELECT CAST(id AS TEXT) FROM words WHERE word=?",
                [word],
                |r| r.get(0),
            )?;
            word_ids.insert(temporary, id);
        }
        map_word_links(&mut manifest.data, &word_ids)?;
        for spec in TABLES {
            let table = spec.name;
            if table == "words" {
                continue;
            }
            for row in &manifest.data[table] {
                check_cancel(cancel)?;
                insert(&tx, table, row, false)?;
            }
        }
        let library = manifest.library.as_mut().unwrap();
        let collection = library.videos.get_or_insert_with(Default::default);
        collection.save_in(&tx)?;
        if let Some(series) = collection.active().and_then(|v| v.series.as_ref()) {
            tx.execute("INSERT INTO app_settings(key,value) VALUES('bilibili_series',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[serde_json::to_string(series)?])?;
        } else {
            tx.execute("DELETE FROM app_settings WHERE key='bilibili_series'", [])?;
        }
        let previous_settings = lib.vault_with_settings()?.1;
        for key in previous_settings.keys() {
            if safe_setting_sync(key)
                && ![
                    "last_page",
                    "navigation_open",
                    "library_group",
                    "last_listening_audio",
                ]
                .contains(&key.as_str())
                && !key.starts_with("chat_draft_")
                && !library.settings.contains_key(key)
            {
                tx.execute("DELETE FROM app_settings WHERE key=?", [key])?;
            }
        }
        for (key, value) in &library.settings {
            ensure!(safe_setting_sync(key), "同步包含私有设置");
            tx.execute("INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",rusqlite::params![key,value])?;
        }
        tx.execute(
            "DELETE FROM app_settings WHERE key LIKE 'video_subtitles_%'",
            [],
        )?;
        for subtitle in &library.subtitles {
            let key = crate::video_subtitles::identity_key(Path::new(&subtitle.video))?;
            tx.execute("INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",rusqlite::params![key,subtitle.subtitle])?;
        }
        let max_time = state
            .records
            .values()
            .map(|e| e.version.modified_ms)
            .max()
            .unwrap_or(0);
        tx.execute(
            "UPDATE cloud_sync_identity SET last_ms=MAX(last_ms,?),applying=0 WHERE singleton=1",
            [max_time.checked_add(1).context("同步时间溢出")?],
        )?;
        tx.execute("DELETE FROM cloud_sync_entities WHERE scope=?", [scope])?;
        for (key, entry) in &state.records {
            check_cancel(cancel)?;
            tx.execute("INSERT INTO cloud_sync_entities(scope,entity_key,value,local_sequence) VALUES(?,?,?,?)",rusqlite::params![scope,key,serde_json::to_string(entry)?,local.sequence])?;
        }
        tx.execute("INSERT INTO cloud_sync_status(scope,last_success,last_error) VALUES(?,?,'') ON CONFLICT(scope) DO UPDATE SET last_success=excluded.last_success,last_error=''",rusqlite::params![scope,chrono::Utc::now().to_rfc3339()])?;
        tx.execute("DELETE FROM cloud_sync_journal WHERE id < (SELECT COALESCE(MAX(id),0)-1000 FROM cloud_sync_journal)",[])?;
        check_cancel(cancel)?;
        let live = state.records.values().filter(|e| e.value.is_some()).count();
        Ok((live, state.records.len() - live))
    })();
    let result = match outcome {
        Ok(count) => tx.commit().map(|_| count).map_err(anyhow::Error::from),
        Err(error) => {
            drop(tx);
            Err(error)
        }
    };
    if result.is_err() {
        if let Some(entries) = sidecar_snapshot.take() {
            crate::video_source::sidecar_restore(entries);
        }
        for path in created {
            let _ = fs::remove_file(path);
        }
        for (source, trash) in moved {
            let _ = fs::rename(trash, source);
        }
    } else if !progress_id_map.is_empty() || !state.aliases.is_empty() {
        let mut progress = crate::video_progress::Progress::load(lib);
        let mut changed = false;
        for (old, new) in &progress_id_map {
            changed |= progress.remap_video_id(old, new);
        }
        for old in state.aliases.keys() {
            let target = alias_target(&state.aliases, old);
            if target != *old {
                changed |= progress.remap_video_id(old, &target);
            }
        }
        if changed {
            progress.save(lib)?;
        }
    }
    result
}
