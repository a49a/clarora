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

fn video_binding_key(video: &crate::video_library::Video) -> Option<String> {
    if let Some(origin) = &video.origin {
        return Some(format!("origin:{}", origin.source_key()));
    }
    video
        .series
        .as_ref()
        .map(|series| format!("series:{}", series.base))
}

fn rebase_local_videos(
    collection: &mut crate::video_library::Collection,
    local: &crate::video_library::Collection,
) {
    for video in &mut collection.items {
        let Some(key) = video_binding_key(video) else {
            continue;
        };
        let Some(existing) = local
            .items
            .iter()
            .find(|candidate| video_binding_key(candidate).as_deref() == Some(key.as_str()))
        else {
            continue;
        };
        video.id = existing.id.clone();
        video.path = existing.path.clone();
        video.keep_local = existing.keep_local;
        if let (Some(series), Some(local_series)) = (&mut video.series, &existing.series) {
            for (index, part) in series.parts.iter_mut().enumerate() {
                let local_part = local_series
                    .parts
                    .iter()
                    .find(|candidate| candidate.number == part.number)
                    .or_else(|| local_series.parts.get(index));
                part.path = local_part.and_then(|candidate| candidate.path.clone());
            }
        }
    }
}

fn rebase_subtitle_paths(
    library: &mut crate::backup::manifest::LibraryState,
    local: &crate::video_library::Collection,
) {
    let mut paths = HashMap::new();
    for video in &library
        .videos
        .as_ref()
        .map(|v| v.items.clone())
        .unwrap_or_default()
    {
        let Some(key) = video_binding_key(video) else {
            continue;
        };
        let Some(existing) = local
            .items
            .iter()
            .find(|candidate| video_binding_key(candidate).as_deref() == Some(key.as_str()))
        else {
            continue;
        };
        paths.insert(
            video.path.to_string_lossy().into_owned(),
            existing.path.to_string_lossy().into_owned(),
        );
        if let (Some(remote), Some(local_series)) = (&video.series, &existing.series) {
            for (index, part) in remote.parts.iter().enumerate() {
                if let Some(path) = &part.path
                    && let Some(local_part) = local_series
                        .parts
                        .iter()
                        .find(|candidate| candidate.number == part.number)
                        .or_else(|| local_series.parts.get(index))
                    && let Some(local_path) = &local_part.path
                {
                    paths.insert(
                        path.to_string_lossy().into_owned(),
                        local_path.to_string_lossy().into_owned(),
                    );
                }
            }
        }
    }
    for subtitle in &mut library.subtitles {
        if let Some(path) = paths.get(&subtitle.video) {
            subtitle.video = path.clone();
        }
    }
    if let Some(position) = library.settings.get_mut("last_video_position")
        && let Ok(mut value) = serde_json::from_str::<serde_json::Value>(position)
        && let Some(path) = value.get("path").and_then(serde_json::Value::as_str)
        && let Some(local) = paths.get(path)
    {
        value["path"] = serde_json::json!(local);
        *position = value.to_string();
    }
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

fn rebind(manifest: &mut Manifest, db: &rusqlite::Connection, cancel: &Cancel) -> Result<()> {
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
            let scope = if cue < 0 {
                crate::video_qa::Scope::All
            } else {
                crate::video_qa::Scope::Cue(cue as usize)
            };
            crate::video_qa::build_for_db(db, Path::new(&binding.path), &cues, scope, 0., "")?.key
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
    let mut manifest = prepared.snapshot.manifest.clone();
    let (video_id_map, video_ref_map) = manifest
        .library
        .as_mut()
        .and_then(|library| library.videos.as_mut())
        .map(|collection| collection.merge_duplicate_sources_in_memory_preserving_protected())
        .unwrap_or_default();
    let progress_id_map = video_id_map;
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
    let mut created = vec![];
    let prepare = (|| -> Result<()> {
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
            // Copy large attachments outside the SQLite write transaction so
            // UI checkpoints/settings writes can proceed while files copy.
            copy_verified(source, &target, file, cancel, &mut created)?;
            mapping.insert(reference.clone(), target.to_string_lossy().into_owned());
        }
        Ok(())
    })();
    if let Err(error) = prepare {
        for path in created {
            let _ = fs::remove_file(path);
        }
        return Err(error);
    }
    let mut moved = vec![];
    let mut synced_subtitles: Vec<(String, String)> = vec![];
    let outcome = (|| -> Result<(usize, usize)> {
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
        let outcome = (|| -> Result<(usize, usize)> {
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
            // Note images are materialized as absolute local paths above; rows keep
            // relative media references like the local database does.
            crate::focus_notes::relativize_images(&mut manifest.data, &lib.root)?;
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
            if let Some(library) = manifest.library.as_mut() {
                let local_videos = crate::video_library::Collection::load(lib).ok();
                if let Some(local_videos) = &local_videos {
                    rebase_subtitle_paths(library, local_videos);
                }
                if let Some(collection) = library.videos.as_mut() {
                    if let Some(local_videos) = &local_videos {
                        rebase_local_videos(collection, local_videos);
                    }
                    collection.save_in(&tx)?;
                }
            }
            synced_subtitles = manifest
                .library
                .as_ref()
                .map(|library| {
                    library
                        .subtitles
                        .iter()
                        .map(|subtitle| (subtitle.video.clone(), subtitle.subtitle.clone()))
                        .collect()
                })
                .unwrap_or_default();
            crate::backup::restore::remap_clip_instance_ids(&tx, &mut manifest.data)?;
            rebind(&mut manifest, &tx, cancel)?;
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
            "DELETE FROM app_settings WHERE key LIKE 'video_subtitles_%' OR key LIKE 'sub:v2:%'",
            [],
        )?;
            for subtitle in &library.subtitles {
                let video = Path::new(&subtitle.video);
                let key = crate::video_subtitles::identity_key_in(&tx, video)?;
                tx.execute("INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",rusqlite::params![key,subtitle.subtitle])?;
                // A later instance projection may change the stable instance id.
                // Keep the path identity as a bridge so the projection can migrate
                // the subtitle to the new instance key instead of losing it.
                for legacy in [
                    crate::video_subtitles::identity_key(video).ok(),
                    crate::video_subtitles::legacy_identity_key(video).ok(),
                    Some(crate::video_subtitles::path_identity_key(video)),
                ]
                .into_iter()
                .flatten()
                {
                    if legacy == key {
                        continue;
                    }
                    tx.execute("INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",rusqlite::params![legacy,subtitle.subtitle])?;
                }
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
        match outcome {
            Ok(count) => tx.commit().map(|_| count).map_err(anyhow::Error::from),
            Err(error) => {
                drop(tx);
                Err(error)
            }
        }
    })();
    if outcome.is_ok() {
        crate::video_subtitles::write_instance_settings(lib, &synced_subtitles)?;
        crate::video_subtitles::migrate_path_subtitles(lib)?;
    }
    if outcome.is_err() {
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
    outcome
}
