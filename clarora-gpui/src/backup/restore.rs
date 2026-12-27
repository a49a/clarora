//! Transactional local import and merge of portable library data.
use super::attachments::{StagedAttachment, file_hash};
use super::check_cancel;
use super::manifest::{
    LibraryState, Manifest, map_manifest, map_media, material_context, safe_setting,
};
use crate::data::{
    Library, Row, id, insert,
    schema::{OPTIONAL_TABLES, TABLES},
    text,
};
use crate::process::Cancel;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

/// Copy restored books before the local commit file plan is built. The
/// subsequent merge sees existing hash-matched targets and does not create
/// duplicate files, so the paths can be adopted by `local_commit`.
pub(super) fn prepare_book_files(
    lib: &Library,
    manifest: &Manifest,
    cancel: &Cancel,
) -> Result<Vec<PathBuf>> {
    let mut created = Vec::new();
    let result = (|| -> Result<()> {
        let Some(library) = &manifest.library else {
            return Ok(());
        };
        let mut existing = BTreeMap::new();
        for entry in fs::read_dir(lib.root.join("pdf"))? {
            let path = entry?.path();
            if path.is_file() && crate::ebook::supported(&path) {
                existing.insert(
                    (
                        file_hash(&path, cancel)?,
                        path.extension()
                            .map(|s| s.to_string_lossy().to_ascii_lowercase())
                            .unwrap_or_default(),
                    ),
                    path,
                );
            }
        }
        for book in &library.books {
            check_cancel(cancel)?;
            let original = PathBuf::from(&book.path);
            if !original.is_file() {
                continue;
            }
            let hash = file_hash(&original, cancel)?;
            let ext = Path::new(&book.name)
                .extension()
                .context("书籍扩展名无效")?
                .to_string_lossy()
                .to_ascii_lowercase();
            ensure!(
                original
                    .extension()
                    .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(&ext)),
                "书籍附件格式不一致"
            );
            if existing.contains_key(&(hash.clone(), ext.clone())) {
                continue;
            }
            let candidate = lib.root.join("pdf").join(&book.name);
            let target = if candidate.exists() {
                let mut stem = Path::new(&book.name)
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                while stem.len() > 180 {
                    stem.pop();
                }
                lib.root
                    .join("pdf")
                    .join(format!("{}-{}.{}", stem, &hash[..32], ext))
            } else {
                candidate
            };
            if target.exists() {
                continue;
            }
            let input = fs::File::open(&original)?;
            let length = input.metadata()?.len();
            let mut output = StagedAttachment::new(&target, Some(&hash))?;
            output.copy(input, cancel)?;
            output.finish(&target, Some(length), cancel)?;
            existing.insert((hash, ext), target.clone());
            created.push(target);
        }
        Ok(())
    })();
    if let Err(error) = result {
        for path in &created {
            let _ = fs::remove_file(path);
        }
        return Err(error);
    }
    Ok(created)
}

pub(super) fn finish_restore(
    lib: &Library,
    manifest: &mut Manifest,
    stage: &Path,
    cancel: &Cancel,
) -> Result<usize> {
    finish_restore_inner(lib, manifest, stage, cancel, None)
}

pub(super) fn finish_restore_with_tx(
    lib: &Library,
    manifest: &mut Manifest,
    stage: &Path,
    cancel: &Cancel,
    tx: &rusqlite::Transaction<'_>,
) -> Result<usize> {
    finish_restore_inner(lib, manifest, stage, cancel, Some(tx))
}

pub(super) fn prune_restore_stage(lib: &Library, stage: &Path) {
    prune_stage(lib, stage);
}

fn finish_restore_inner(
    lib: &Library,
    manifest: &mut Manifest,
    stage: &Path,
    cancel: &Cancel,
    tx: Option<&rusqlite::Transaction<'_>>,
) -> Result<usize> {
    let mut created = vec![];
    let result = (|| {
        let mut relocated: HashMap<String, String> = HashMap::new();
        let mut existing = BTreeMap::new();
        if let Some(library) = &mut manifest.library {
            for entry in fs::read_dir(lib.root.join("pdf"))? {
                let path = entry?.path();
                if path.is_file() && crate::ebook::supported(&path) {
                    existing.insert(
                        (
                            file_hash(&path, cancel)?,
                            path.extension()
                                .map(|s| s.to_string_lossy().to_ascii_lowercase())
                                .unwrap_or_default(),
                        ),
                        path,
                    );
                }
            }
            for book in &mut library.books {
                check_cancel(cancel)?;
                if let Some(path) = relocated.get(&book.path) {
                    book.path = path.clone();
                    continue;
                }
                let original = PathBuf::from(&book.path);
                let hash = file_hash(&original, cancel)?;
                let ext = Path::new(&book.name)
                    .extension()
                    .context("书籍扩展名无效")?
                    .to_string_lossy()
                    .to_ascii_lowercase();
                ensure!(
                    original
                        .extension()
                        .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(&ext)),
                    "书籍附件格式不一致"
                );
                let target = if let Some(path) = existing.get(&(hash.clone(), ext.clone())) {
                    path.clone()
                } else {
                    let candidate = lib.root.join("pdf").join(&book.name);
                    let target = if candidate.exists() {
                        let mut stem = Path::new(&book.name)
                            .file_stem()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        while stem.len() > 180 {
                            stem.pop();
                        }
                        lib.root
                            .join("pdf")
                            .join(format!("{}-{}.{}", stem, &hash[..32], ext))
                    } else {
                        candidate
                    };
                    if target.exists() {
                        ensure!(file_hash(&target, cancel)? == hash, "书库恢复目标名称冲突");
                    } else {
                        let input = fs::File::open(&original)?;
                        let length = input.metadata()?.len();
                        let mut output = StagedAttachment::new(&target, Some(&hash))?;
                        output.copy(input, cancel)?;
                        output.finish(&target, Some(length), cancel)?;
                        created.push(target.clone());
                    }
                    existing.insert((hash, ext), target.clone());
                    target
                };
                relocated.insert(book.path.clone(), target.to_string_lossy().into_owned());
            }
        }
        map_manifest(manifest, |path| {
            Ok(relocated.get(path).cloned().unwrap_or_else(|| path.into()))
        })?;
        match tx {
            Some(tx) => {
                merge_snapshot_tx(lib, tx, &manifest.data, manifest.library.as_ref(), cancel)
            }
            None => {
                merge_snapshot_via_commit(lib, &manifest.data, manifest.library.as_ref(), cancel)
            }
        }
    })();
    if result.is_err() {
        for path in created {
            let _ = fs::remove_file(path);
        }
    }
    if result.is_ok() && tx.is_none() {
        prune_stage(lib, stage);
    }
    result
}

fn references(value: &Value, path: &str, depth: u8) -> bool {
    if depth > 8 {
        return false;
    }
    match value {
        Value::String(value) => {
            value == path
                || serde_json::from_str::<Value>(value)
                    .is_ok_and(|v| references(&v, path, depth + 1))
        }
        Value::Array(values) => values.iter().any(|v| references(v, path, depth + 1)),
        Value::Object(values) => values.values().any(|v| references(v, path, depth + 1)),
        _ => false,
    }
}
fn prune_stage(lib: &Library, stage: &Path) {
    // Cleanup after the atomic DB commit is conservative: a failed read keeps files.
    let Ok((data, settings)) = lib.vault_with_settings() else {
        return;
    };
    let Ok(data) = serde_json::to_value(data) else {
        return;
    };
    let Ok(settings) = serde_json::to_value(settings) else {
        return;
    };
    if let Ok(entries) = fs::read_dir(stage) {
        for entry in entries.flatten() {
            let path = entry.path();
            let value = path.to_string_lossy();
            let relative = path
                .strip_prefix(&lib.root)
                .ok()
                .map(|path| path.to_string_lossy().replace('\\', "/"));
            let referenced = references(&data, &value, 0)
                || references(&settings, &value, 0)
                || relative.as_ref().is_some_and(|relative| {
                    references(&data, relative, 0) || references(&settings, relative, 0)
                });
            if path.is_file() && !referenced {
                let sidecar_base = path.file_name().and_then(|name| {
                    name.to_str()
                        .and_then(|name| name.strip_suffix(".clarora-video-source.json"))
                        .map(|base| {
                            let base = base.strip_prefix('.').unwrap_or(base);
                            path.with_file_name(base)
                        })
                });
                if sidecar_base.as_ref().is_some_and(|base| {
                    let base = base.to_string_lossy();
                    references(&data, &base, 0) || references(&settings, &base, 0)
                }) {
                    continue;
                }
                let _ = fs::remove_file(path);
            }
        }
    }
    let _ = fs::remove_dir(stage);
}
pub fn merge(lib: &Library, data: &BTreeMap<String, Vec<Row>>) -> Result<usize> {
    merge_cancellable(lib, data, &crate::process::cancel_token())
}
fn merge_cancellable(
    lib: &Library,
    data: &BTreeMap<String, Vec<Row>>,
    cancel: &Cancel,
) -> Result<usize> {
    merge_snapshot_via_commit(lib, data, None, cancel)
}
pub(super) fn merge_with_tx(
    lib: &Library,
    data: &BTreeMap<String, Vec<Row>>,
    tx: &rusqlite::Transaction<'_>,
) -> Result<usize> {
    merge_snapshot_tx(lib, tx, data, None, &crate::process::cancel_token())
}

fn merge_snapshot_via_commit(
    lib: &Library,
    original_data: &BTreeMap<String, Vec<Row>>,
    library: Option<&LibraryState>,
    cancel: &Cancel,
) -> Result<usize> {
    let mut imported = 0usize;
    crate::backup::local_commit::commit_db(&lib.root, Some(cancel), |tx| {
        imported = merge_snapshot_tx(lib, tx, original_data, library, cancel)?;
        Ok(())
    })?;
    Ok(imported)
}

fn merge_snapshot_tx(
    lib: &Library,
    tx: &rusqlite::Transaction<'_>,
    original_data: &BTreeMap<String, Vec<Row>>,
    library: Option<&LibraryState>,
    cancel: &Cancel,
) -> Result<usize> {
    check_cancel(cancel)?;
    crate::backup::check_cancel(cancel)?;
    tx.busy_timeout(Duration::from_secs(10))?;
    let mut data = original_data.clone();
    for table in OPTIONAL_TABLES {
        data.entry((*table).into()).or_default();
    }
    // Old archives may contain an unfinished interval. Seal it at its last
    // checkpoint before merging so a stale open interval cannot inflate stats.
    crate::focus_periods::seal_open_for_snapshot(&mut data);
    let mut library = library.cloned();
    if let Some(library) = &mut library {
        prepare_library(lib, tx, &mut data, library, cancel)?;
    }
    // Restore/import materialize attachments by absolute path; notes keep
    // library-relative media references so moving the library stays valid.
    crate::focus_notes::relativize_images(&mut data, &lib.root)?;
    let data = &data;
    let mut mapping: HashMap<(String, String), String> = HashMap::new();
    let mut imported = 0;
    for spec in TABLES {
        let table = spec.name;
        if ["review_schedule", "study_stats", "discover_favorites"].contains(&table) {
            continue;
        }
        if table == "audio_stars" || table == "audio_stats" {
            for original in data.get(table).context("缺少音频关联表")? {
                check_cancel(cancel)?;
                let old = text(original, "audio_id");
                let Some(mapped) = mapping.get(&("audio".into(), old)) else {
                    continue;
                };
                let mut row = original.clone();
                row.insert("audio_id".into(), json!(mapped));
                if table == "audio_stats" {
                    // Repeated restores are idempotent and never reduce a local
                    // total; match the mobile merge rule.
                    tx.execute(
                        "INSERT INTO audio_stats(audio_id,listen_seconds,updated_at) VALUES(?,?,?)
                         ON CONFLICT(audio_id) DO UPDATE SET
                           listen_seconds=max(audio_stats.listen_seconds,excluded.listen_seconds),
                           updated_at=CASE WHEN excluded.updated_at > audio_stats.updated_at THEN excluded.updated_at ELSE audio_stats.updated_at END",
                        rusqlite::params![
                            mapped,
                            row["listen_seconds"].as_f64().unwrap_or(0.),
                            text(&row, "updated_at")
                        ],
                    )?;
                } else {
                    insert(tx, table, &row, true)?;
                }
            }
            continue;
        }
        let kind = spec.card.map_or_else(
            || match table {
                "listening_practices" => "practice",
                "listening_audios" => "audio",
                _ => "record",
            },
            crate::data::CardKind::as_str,
        );
        for original in data.get(table).context("缺少资料表")? {
            check_cancel(cancel)?;
            let mut row = original.clone();
            let old = text(&row, "id");
            if table == "ai_records" {
                crate::clip_marks::map_audio(&mut row, &mapping)?;
                crate::annotations::map_audio(&mut row, &mapping)?;
                crate::audio_tools::map_record(&mut row, &mapping)?;
            }
            let mut existing = None;
            if table == "words" {
                existing = tx
                    .query_row(
                        "SELECT CAST(id AS TEXT) FROM words WHERE word=?",
                        [text(&row, "word")],
                        |r| r.get::<_, String>(0),
                    )
                    .ok();
            }
            if table == "listening_practices" {
                existing = tx
                    .query_row(
                        "SELECT id FROM listening_practices WHERE lower(name)=lower(?)",
                        [text(&row, "name")],
                        |r| r.get::<_, String>(0),
                    )
                    .ok();
            }
            if table == "listening_audios" {
                let practice = mapping
                    .get(&("practice".into(), text(&row, "practice_id")))
                    .context("备份音频的练习组缺失")?;
                row.insert("practice_id".into(), json!(practice));
                existing = tx
                    .query_row(
                        "SELECT id FROM listening_audios WHERE practice_id=? AND name=?",
                        rusqlite::params![practice, text(&row, "name")],
                        |r| r.get::<_, String>(0),
                    )
                    .ok();
            }
            if existing.is_none() && table != "words" {
                existing = tx
                    .query_row(&format!("SELECT id FROM {table} WHERE id=?"), [&old], |r| {
                        r.get::<_, String>(0)
                    })
                    .ok();
            }
            let key = if let Some(existing) = existing {
                if table == "focus_segments" {
                    merge_focus_segment(tx, &existing, &row)?;
                } else if table == "focus_sessions" {
                    merge_focus_round(tx, &existing, &row)?;
                }
                if table == "listening_practices" || table == "listening_audios" {
                    let target = if table == "listening_practices" {
                        "listening_practices"
                    } else {
                        "listening_audios"
                    };
                    let note = text(&row, "note");
                    if !note.trim().is_empty() {
                        tx.execute(
                            &format!(
                                "UPDATE {target} SET note=?
                                 WHERE id=? AND trim(coalesce(note,''))=''"
                            ),
                            rusqlite::params![note, existing],
                        )?;
                    }
                }
                if table == "ai_records"
                    && text(&row, "kind") == "chat"
                    && let Some(library) = &library
                {
                    repair_chat_context(tx, &existing, &text(&row, "payload"), library)?;
                }
                existing
            } else {
                if table == "words" {
                    row.remove("id");
                }
                insert(tx, table, &row, false)?;
                imported += 1;
                if table == "words" {
                    tx.last_insert_rowid().to_string()
                } else {
                    old.clone()
                }
            };
            mapping.insert((kind.into(), old), key);
        }
    }
    for row in data.get("review_schedule").context("缺少复习记录")? {
        check_cancel(cancel)?;
        let mut row = row.clone();
        let kind = text(&row, "card_kind");
        let Some(key) = mapping.get(&(kind.clone(), text(&row, "card_id"))) else {
            continue;
        };
        row.insert("card_id".into(), json!(key));
        let previous=tx.query_row("SELECT coalesce(last_graded_at,'') FROM review_schedule WHERE card_kind=? AND card_id=?",rusqlite::params![kind,key],|r|r.get::<_,String>(0)).ok();
        if previous.is_some_and(|old| {
            crate::data::review_time(&old)
                >= crate::data::review_time(&text(&row, "last_graded_at"))
        }) {
            continue;
        }
        tx.execute(
            "DELETE FROM review_schedule WHERE card_kind=? AND card_id=?",
            rusqlite::params![kind, key],
        )?;
        insert(tx, "review_schedule", &row, false)?;
    }
    for row in data.get("study_stats").context("缺少统计记录")? {
        check_cancel(cancel)?;
        tx.execute("INSERT INTO study_stats(day,listen_seconds,review_count,pomodoro_count) VALUES(?,?,?,?) ON CONFLICT(day) DO UPDATE SET listen_seconds=max(listen_seconds,excluded.listen_seconds),review_count=max(review_count,excluded.review_count),pomodoro_count=max(pomodoro_count,excluded.pomodoro_count)",rusqlite::params![text(row,"day"),row["listen_seconds"].as_f64().unwrap_or(0.),row["review_count"].as_f64().unwrap_or(0.),row["pomodoro_count"].as_f64().unwrap_or(0.)])?;
    }
    for row in data.get("discover_favorites").context("缺少收藏")? {
        check_cancel(cancel)?;
        let mut row = row.clone();
        let key = text(&row, "key");
        let mut payload: Value = serde_json::from_str(&text(&row, "payload"))?;
        if let Some((kind, old)) = key.split_once(':')
            && let Some(mapped) = mapping.get(&(kind.into(), old.into()))
        {
            let key = format!("{kind}:{mapped}");
            payload["key"] = json!(key);
            row.insert("key".into(), json!(key));
            row.insert("payload".into(), json!(payload.to_string()));
        }
        insert(tx, "discover_favorites", &row, true)?;
    }
    if let Some(library) = &mut library {
        merge_library(lib, tx, library, &mapping, cancel)?;
    }
    check_cancel(cancel)?;
    Ok(imported)
}
fn repair_chat_context(
    db: &rusqlite::Connection,
    id: &str,
    incoming: &str,
    library: &LibraryState,
) -> Result<()> {
    use rusqlite::OptionalExtension;
    let Ok(imported) = serde_json::from_str::<Value>(incoming) else {
        return Ok(());
    };
    let Some(context) = imported["context"].as_str().filter(|context| {
        library
            .contexts
            .iter()
            .any(|binding| binding.context == *context)
    }) else {
        return Ok(());
    };
    let previous: Option<String> = db
        .query_row(
            "SELECT payload FROM ai_records WHERE id=? AND kind='chat'",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(mut previous) = previous.and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
    else {
        return Ok(());
    };
    if previous["context"] != context {
        if let Some(old) = previous["context"].as_str() {
            let draft = setting_in(db, &format!("chat_draft_{old}"))?;
            if !draft.is_empty() {
                preserve_setting(db, &format!("chat_draft_{context}"), &draft)?;
            }
        }
        previous["context"] = json!(context);
        db.execute(
            "UPDATE ai_records SET payload=? WHERE id=?",
            rusqlite::params![previous.to_string(), id],
        )?;
    }
    Ok(())
}
pub(super) fn setting_in(db: &rusqlite::Connection, key: &str) -> Result<String> {
    use rusqlite::OptionalExtension;
    Ok(db
        .query_row("SELECT value FROM app_settings WHERE key=?", [key], |row| {
            row.get(0)
        })
        .optional()?
        .unwrap_or_default())
}
fn usable_file(path: &Path) -> bool {
    path.is_file() && fs::metadata(path).is_ok_and(|meta| meta.len() > 0)
}
fn preserve_setting(db: &rusqlite::Connection, key: &str, value: &str) -> Result<()> {
    let existing = setting_in(db, key)?;
    if key == "video_progress_v1" {
        return merge_video_progress(db, &existing, value);
    }
    let usable = if existing.is_empty() {
        false
    } else if ["pdf_current", "last_video_position"].contains(&key) {
        serde_json::from_str::<Value>(&existing)
            .ok()
            .and_then(|value| value["path"].as_str().map(PathBuf::from))
            .is_some_and(|path| usable_file(&path))
    } else if key.starts_with("video_subtitles_") {
        usable_file(Path::new(&existing))
    } else {
        true
    };
    if !usable {
        db.execute("INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",rusqlite::params![key,value])?;
    }
    Ok(())
}
/// Restore merges the imported progress map into the local one instead of
/// keeping or replacing the whole entity: new videos keep their backup
/// positions, while an existing local item only loses to a newer record.
fn merge_video_progress(db: &rusqlite::Connection, existing: &str, incoming: &str) -> Result<()> {
    let Some(merged) = crate::video_progress::Progress::merge_saved(existing, incoming) else {
        return Ok(());
    };
    if merged == existing {
        return Ok(());
    }
    db.execute(
        "INSERT INTO app_settings(key,value) VALUES('video_progress_v1',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [merged],
    )?;
    Ok(())
}
fn prepare_library(
    _lib: &Library,
    db: &rusqlite::Connection,
    data: &mut BTreeMap<String, Vec<Row>>,
    library: &mut LibraryState,
    cancel: &Cancel,
) -> Result<()> {
    let mut mapped = HashMap::<String, String>::new();
    if let Some(imported) = &library.videos {
        use crate::video_library::Collection;
        let mut current =
            Collection::from_settings(&Collection::saved_settings(db)?)?.unwrap_or_default();
        current.merge_duplicate_sources_in_memory();
        let initially_empty = current.items.is_empty();
        let mut repaired = HashMap::<String, String>::new();
        let mut video_ids = HashMap::<String, String>::new();
        for video in &imported.items {
            check_cancel(cancel)?;
            let old = current.items.iter_mut().find(|old| {
                old.id == video.id
                    || video.series.as_ref().is_some_and(|series| {
                        old.series.as_ref().is_some_and(|current| {
                            current.base == series.base
                                && !(video.keep_local
                                    && old.keep_local
                                    && crate::video_library::protected_series_conflict(
                                        current, series,
                                    ))
                        })
                    })
                    || video.origin.as_ref().is_some_and(|origin| {
                        old.origin
                            .as_ref()
                            .is_some_and(|old| old.source_key() == origin.source_key())
                            && !(video.keep_local
                                && old.keep_local
                                && usable_file(&video.path)
                                && usable_file(&old.path)
                                && video.path != old.path)
                            && !(video.keep_local
                                && old.keep_local
                                && video.series.as_ref().is_some_and(|imported| {
                                    old.series.as_ref().is_some_and(|current| {
                                        crate::video_library::protected_series_conflict(
                                            current, imported,
                                        )
                                    })
                                }))
                    })
            });
            if let Some(old) = &old {
                video_ids.insert(video.id.clone(), old.id.clone());
            } else {
                video_ids.insert(video.id.clone(), video.id.clone());
            }
            if let Some(old) = old {
                if old.group.is_empty() && !video.group.is_empty() {
                    old.group = video.group.clone();
                }
                if old.origin.is_none() {
                    old.origin = video.origin.clone();
                } else if let (Some(old_origin), Some(imported)) = (&mut old.origin, &video.origin)
                    && imported.requires_credentials
                    && old_origin.source_key() == imported.source_key()
                {
                    old_origin.requires_credentials = true;
                }
                if video.keep_local {
                    old.keep_local = true;
                }
                if let (Some(existing), Some(source)) = (&mut old.series, &video.series) {
                    for part in &source.parts {
                        if let Some(path) = &part.path {
                            if let Some(target) =
                                existing.parts.iter_mut().find(|p| p.number == part.number)
                            {
                                if video.keep_local && usable_file(path) {
                                    // A user-linked/protected part from the backup
                                    // wins over an existing local cache file.
                                    target.path = Some(path.clone());
                                } else if let Some(target_path) = &target.path {
                                    let part_index = source
                                        .parts
                                        .iter()
                                        .position(|candidate| candidate.number == part.number)
                                        .unwrap_or(0);
                                    let trusted =
                                        crate::video_source::Origin::from_bilibili_series(
                                            source, part_index,
                                        )
                                        .is_ok_and(
                                            |origin| {
                                                crate::video_source::media_matches_origin(
                                                    target_path,
                                                    &origin,
                                                )
                                            },
                                        );
                                    if usable_file(target_path) && trusted {
                                        mapped.insert(
                                            path.to_string_lossy().into_owned(),
                                            target_path.to_string_lossy().into_owned(),
                                        );
                                    } else {
                                        repaired.insert(
                                            target_path.to_string_lossy().into_owned(),
                                            path.to_string_lossy().into_owned(),
                                        );
                                        target.path = Some(path.clone());
                                    }
                                } else {
                                    target.path = Some(path.clone());
                                }
                            } else {
                                existing.parts.push(part.clone());
                            }
                        } else if !existing
                            .parts
                            .iter()
                            .any(|existing| existing.number == part.number)
                        {
                            existing.parts.push(part.clone());
                        }
                    }
                    if video.keep_local && usable_file(&video.path) {
                        old.keep_local = true;
                        old.path = video.path.clone();
                        if let Some(current) = source
                            .parts
                            .get(source.current.unwrap_or(source.requested))
                            .and_then(|part| {
                                existing.parts.iter().position(|p| p.number == part.number)
                            })
                        {
                            existing.current = Some(current);
                        }
                    } else if !usable_file(&old.path) {
                        old.path = PathBuf::from(
                            repaired
                                .get(&old.path.to_string_lossy().into_owned())
                                .cloned()
                                .unwrap_or_else(|| video.path.to_string_lossy().into_owned()),
                        );
                    }
                    existing.parts.sort_by_key(|part| part.number);
                    if let Some(target) = source
                        .parts
                        .iter()
                        .find(|part| part.path.as_ref() == Some(&video.path))
                        .and_then(|source| {
                            existing
                                .parts
                                .iter()
                                .find(|part| part.number == source.number)
                        })
                        .and_then(|part| part.path.as_ref())
                    {
                        mapped.insert(
                            video.path.to_string_lossy().into_owned(),
                            target.to_string_lossy().into_owned(),
                        );
                    }
                } else if video.keep_local && usable_file(&video.path) {
                    // Keep the protected media restored from the backup instead
                    // of silently rebinding the favorite to another local file.
                    old.keep_local = true;
                    old.path = video.path.clone();
                } else if usable_file(&old.path)
                    && old.origin.as_ref().is_none_or(|origin| {
                        crate::video_source::media_matches_origin(&old.path, origin)
                    })
                {
                    mapped.insert(
                        video.path.to_string_lossy().into_owned(),
                        old.path.to_string_lossy().into_owned(),
                    );
                } else {
                    repaired.insert(
                        old.path.to_string_lossy().into_owned(),
                        video.path.to_string_lossy().into_owned(),
                    );
                    old.path = video.path.clone();
                }
            } else {
                current.items.push(video.clone());
            }
        }
        // A reused local cache sidecar may already record a credential
        // requirement that the imported anonymous origin lacks; keep it.
        for video in &mut current.items {
            if let Some(origin) = &mut video.origin
                && crate::video_source::Origin::read_sidecar(&video.path).is_some_and(|existing| {
                    existing.source_key() == origin.source_key() && existing.requires_credentials
                })
            {
                origin.requires_credentials = true;
            }
        }
        for group in &imported.groups {
            if !current.groups.iter().any(|name| name == group) {
                current.groups.push(group.clone());
            }
        }
        current.sync_groups();
        // A deliberate deselection in an existing library stays deselected.
        if initially_empty {
            current.selected = imported.selected.clone();
        }
        let value = setting_in(db, "last_video_position")?;
        if let Ok(mut position) = serde_json::from_str::<Value>(&value)
            && let Some(path) = position["path"].as_str().and_then(|old| repaired.get(old))
        {
            position["path"] = json!(path);
            db.execute(
                "UPDATE app_settings SET value=? WHERE key='last_video_position'",
                [position.to_string()],
            )?;
        }
        current.validate()?;
        // Materialize locations before clip/QA remapping reads them.
        current.save_in(db)?;
        if initially_empty && !current.items.is_empty() {
            db.execute(
                "INSERT INTO app_settings(key,value) VALUES('video_model_v1','1') ON CONFLICT(key) DO UPDATE SET value='1'",
                [],
            )?;
        }
        library.videos = Some(current);
        if let Some(value) = library.settings.get_mut("video_progress_v1")
            && let Ok(mut state) = serde_json::from_str::<Value>(value)
        {
            let favorite_map = video_ids
                .iter()
                .map(|(old, new)| {
                    (
                        crate::video_model::favorite_uuid(old),
                        crate::video_model::favorite_uuid(new),
                    )
                })
                .collect::<HashMap<_, _>>();
            let remap = |key: &str| -> String {
                if let Some(rest) = key.strip_prefix("v:") {
                    let Some((id, part)) = rest.split_once(':') else {
                        return key.to_owned();
                    };
                    return match video_ids.get(id) {
                        Some(mapped) if mapped != id => format!("v:{mapped}:{part}"),
                        _ => key.to_owned(),
                    };
                }
                if let Some(rest) = key.strip_prefix("vp:v2:") {
                    let Some((favorite, tail)) = rest.split_once(':') else {
                        return key.to_owned();
                    };
                    return match favorite_map.get(favorite) {
                        Some(mapped) if mapped != favorite => {
                            format!("vp:v2:{mapped}:{tail}")
                        }
                        _ => key.to_owned(),
                    };
                }
                if let Some(favorite) = key.strip_prefix("parts:v2:") {
                    return match favorite_map.get(favorite) {
                        Some(mapped) if mapped != favorite => format!("parts:v2:{mapped}"),
                        _ => key.to_owned(),
                    };
                }
                key.to_owned()
            };
            if let Some(recent) = state.get_mut("recent")
                && let Some(key) = recent.as_str()
            {
                *recent = json!(remap(key));
            }
            if let Some(items) = state.get_mut("items").and_then(Value::as_object_mut) {
                let mut remapped = serde_json::Map::new();
                for (key, item) in std::mem::take(items) {
                    remapped.insert(remap(&key), item);
                }
                *items = remapped;
            }
            if let Some(parts) = state.get_mut("parts").and_then(Value::as_object_mut) {
                let mut remapped = serde_json::Map::new();
                for (key, anchor) in std::mem::take(parts) {
                    remapped.insert(remap(&key), anchor);
                }
                *parts = remapped;
            }
            *value = state.to_string();
        }
    }
    library.map_paths(&mut |path| Ok(mapped.get(path).cloned().unwrap_or_else(|| path.into())))?;
    map_media(data, |path| {
        Ok(mapped.get(path).cloned().unwrap_or_else(|| path.into()))
    })?;
    crate::clip_marks::map_sources(data, &mapped)?;
    remap_clip_instance_ids(db, data)?;
    if let Some(videos) = &library.videos {
        videos.save_in(db)?;
    }
    let mut contexts = HashMap::new();
    for binding in &mut library.contexts {
        check_cancel(cancel)?;
        let material = if let Some(cue) = binding.cue {
            let subtitle = library
                .subtitles
                .iter()
                .find(|s| s.video == binding.path)
                .context("备份材料缺少视频字幕")?;
            let cues = crate::subtitles::parse(&fs::read_to_string(&subtitle.subtitle)?);
            let scope = if cue < 0 {
                crate::video_qa::Scope::All
            } else {
                crate::video_qa::Scope::Cue(cue as usize)
            };
            let origin = library.videos.as_ref().and_then(|videos| {
                videos.items.iter().find_map(|video| {
                    if video.path == Path::new(&binding.path) {
                        return video.origin.clone();
                    }
                    let series = video.series.as_ref()?;
                    let index = series
                        .parts
                        .iter()
                        .position(|part| part.path.as_deref() == Some(Path::new(&binding.path)))?;
                    crate::video_source::Origin::from_bilibili_series(series, index).ok()
                })
            });
            let legacy = match &origin {
                Some(origin) => crate::video_qa::build_for_origin(
                    origin,
                    Path::new(&binding.path),
                    &cues,
                    scope,
                    0.,
                    "",
                )?,
                None => crate::video_qa::build(Path::new(&binding.path), &cues, scope, 0., "")?,
            };
            let instance = match &origin {
                Some(origin) => crate::video_qa::build_for_db_with_origin(
                    origin,
                    db,
                    Path::new(&binding.path),
                    &cues,
                    scope,
                    0.,
                    "",
                )?,
                None => crate::video_qa::build_for_db(
                    db,
                    Path::new(&binding.path),
                    &cues,
                    scope,
                    0.,
                    "",
                )?,
            };
            let legacy_context = material_context(&binding.page, &legacy.key);
            let instance_context = material_context(&binding.page, &instance.key);
            // Prefer the destination instance even for old backups without
            // instance_id: the context map rewrites the historical hash, and
            // keeping legacy.key would make the record invisible after the
            // empty restore sets video_model_v1.
            if instance.key != legacy.key {
                instance.key
            } else if binding.context == legacy_context || binding.context == instance_context {
                legacy.key
            } else {
                instance.key
            }
        } else {
            binding.path.clone()
        };
        let context = material_context(&binding.page, &material);
        contexts.insert(binding.context.clone(), context.clone());
        binding.context = context;
    }
    for row in data
        .get_mut("ai_records")
        .into_iter()
        .flatten()
        .filter(|row| text(row, "kind") == "chat")
    {
        if let Ok(mut payload) = serde_json::from_str::<Value>(&text(row, "payload"))
            && let Some(context) = payload["context"]
                .as_str()
                .and_then(|old| contexts.get(old))
        {
            payload["context"] = json!(context);
            row.insert("payload".into(), json!(payload.to_string()));
        }
    }
    let mut drafts = vec![];
    library.settings.retain(|key, value| {
        if let Some(context) = key
            .strip_prefix("chat_draft_")
            .and_then(|old| contexts.get(old))
        {
            drafts.push((format!("chat_draft_{context}"), value.clone()));
            false
        } else {
            true
        }
    });
    library.settings.extend(drafts);
    Ok(())
}
/// A later finalized snapshot must be able to complete a segment that an
/// earlier in-progress snapshot sealed at a shorter checkpoint. Never touch an
/// open local segment, and never shorten an already closed one.
fn merge_focus_segment(db: &rusqlite::Connection, id: &str, incoming: &Row) -> Result<()> {
    use rusqlite::OptionalExtension;
    let existing: Option<(Option<i64>, i64)> = db
        .query_row(
            "SELECT ended_ms,checkpoint_ms FROM focus_segments WHERE id=?",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((existing_end, existing_checkpoint)) = existing else {
        return Ok(());
    };
    let Some(existing_end) = existing_end else {
        return Ok(());
    };
    let Some(incoming_end) = incoming.get("ended_ms").and_then(Value::as_u64) else {
        return Ok(());
    };
    let incoming_end = i64::try_from(incoming_end).unwrap_or(i64::MAX);
    if incoming_end <= existing_end {
        return Ok(());
    }
    let incoming_checkpoint = incoming
        .get("checkpoint_ms")
        .and_then(Value::as_u64)
        .and_then(|value| i64::try_from(value).ok())
        .unwrap_or(incoming_end);
    db.execute(
        "UPDATE focus_segments SET ended_ms=?, checkpoint_ms=MAX(?, checkpoint_ms) WHERE id=? AND ended_ms IS NOT NULL",
        rusqlite::params![incoming_end, incoming_checkpoint.max(existing_checkpoint), id],
    )?;
    Ok(())
}

/// Merge a duplicate focus round instead of keeping the first snapshot. This is
/// what lets restore of an in-progress snapshot followed by its finalized
/// snapshot agree on both the round and its segments.
fn merge_focus_round(db: &rusqlite::Connection, id: &str, incoming: &Row) -> Result<()> {
    use rusqlite::OptionalExtension;
    let existing: Option<(i64, i64, i64, i64, Option<i64>, i64)> = db
        .query_row(
            "SELECT ended_ms,actual_ms,goal_ms,distractions,fatigue,review_pending FROM focus_sessions WHERE id=?",
            [id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .optional()?;
    let Some((ended, actual, goal, distractions, _fatigue, _review_pending)) = existing else {
        return Ok(());
    };
    let incoming_ended = incoming
        .get("ended_ms")
        .and_then(Value::as_u64)
        .and_then(|value| i64::try_from(value).ok())
        .unwrap_or(ended);
    let incoming_actual = incoming
        .get("actual_ms")
        .and_then(Value::as_u64)
        .and_then(|value| i64::try_from(value).ok())
        .unwrap_or(actual);
    let incoming_goal = incoming
        .get("goal_ms")
        .and_then(Value::as_u64)
        .and_then(|value| i64::try_from(value).ok())
        .unwrap_or(goal);
    let incoming_distractions = incoming
        .get("distractions")
        .and_then(Value::as_u64)
        .and_then(|value| i64::try_from(value).ok());
    let incoming_fatigue = incoming
        .get("fatigue")
        .and_then(Value::as_u64)
        .and_then(|value| i64::try_from(value).ok());
    let incoming_pending = incoming
        .get("review_pending")
        .and_then(Value::as_u64)
        .and_then(|value| i64::try_from(value).ok());
    // Do not early-return on equal duration: a later snapshot can add a
    // fatigue grade (or clear review_pending) without changing time.
    db.execute(
        "UPDATE focus_sessions SET ended_ms=MAX(ended_ms,?), actual_ms=MAX(actual_ms,?), goal_ms=MAX(goal_ms,?), distractions=MAX(distractions,?),
         fatigue=COALESCE(fatigue,?), review_pending=MIN(review_pending,?) WHERE id=?",
        rusqlite::params![
            incoming_ended,
            incoming_actual,
            incoming_goal,
            incoming_distractions.unwrap_or(distractions),
            incoming_fatigue,
            incoming_pending.unwrap_or(1),
            id
        ],
    )?;
    Ok(())
}

pub(crate) fn remap_clip_instance_ids(
    db: &rusqlite::Connection,
    data: &mut BTreeMap<String, Vec<Row>>,
) -> Result<()> {
    for row in data
        .get_mut("ai_records")
        .into_iter()
        .flatten()
        .filter(|row| text(row, "kind") == "clip_origin")
    {
        let Ok(mut payload) = serde_json::from_str::<Value>(&text(row, "payload")) else {
            continue;
        };
        if payload["source"]["page"].as_str() != Some("video") {
            continue;
        }
        let Some(path) = payload["source"]["key"].as_str() else {
            continue;
        };
        if let Some(instance) = crate::video_model::instance_for_path_in(db, Path::new(path))? {
            payload["instance_id"] = json!(instance);
            payload["source"]["instance_id"] = json!(instance);
            row.insert("payload".into(), json!(payload.to_string()));
        }
    }
    Ok(())
}

fn merge_library(
    _lib: &Library,
    db: &rusqlite::Connection,
    library: &mut LibraryState,
    mapping: &HashMap<(String, String), String>,
    cancel: &Cancel,
) -> Result<()> {
    if let Some(videos) = &library.videos {
        videos.save_in(db)?;
        if let Some(series) = videos.active().and_then(|v| v.series.as_ref()) {
            preserve_setting(db, "bilibili_series", &serde_json::to_string(series)?)?;
        }
    }
    for subtitle in &library.subtitles {
        check_cancel(cancel)?;
        let key = crate::video_subtitles::identity_key_in(db, Path::new(&subtitle.video))?;
        let existing = setting_in(db, &key)?;
        if existing.is_empty() || !usable_file(Path::new(&existing)) {
            crate::video_subtitles::clear_v2_for_path(db, Path::new(&subtitle.video))?;
        }
        preserve_setting(db, &key, &subtitle.subtitle)?;
    }
    for (key, value) in &library.settings {
        check_cancel(cancel)?;
        ensure!(safe_setting(key), "备份包含不允许的设置");
        let (mut key, mut value) = (key.clone(), value.clone());
        if let Some(id) = key.strip_prefix("key_points_")
            && let Some(mapped) = mapping.get(&("audio".into(), id.into()))
        {
            key = format!("key_points_{mapped}");
        }
        if ["library_group", "last_listening_audio"].contains(&key.as_str())
            && let Some(mapped) = mapping.get(&(
                if key == "library_group" {
                    "practice"
                } else {
                    "audio"
                }
                .into(),
                value.clone(),
            ))
        {
            value = mapped.clone();
        }
        if key == "last_listening_position" {
            let mut position: Value = serde_json::from_str(&value)?;
            if let Some(id) = position["id"]
                .as_str()
                .and_then(|id| mapping.get(&("audio".into(), id.into())))
            {
                position["id"] = json!(id);
                value = position.to_string();
            }
        }
        preserve_setting(db, &key, &value)?;
    }
    Ok(())
}
/// Snapshot an RN SQLite library read-only, copy attachments and merge into GPUI's own DB.
pub fn import_sqlite(lib: &Library, path: &Path) -> Result<usize> {
    let source =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    source.busy_timeout(std::time::Duration::from_secs(10))?;
    source.execute_batch("BEGIN")?;
    let mut data = BTreeMap::new();
    for spec in TABLES {
        let table = spec.name;
        let columns = spec.columns;
        let exists: i64 = source.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?",
            [table],
            |r| r.get(0),
        )?;
        if exists == 0 && (table == "sentence_cards" || OPTIONAL_TABLES.contains(&table)) {
            data.insert(table.to_string(), vec![]);
            continue;
        }
        ensure!(exists > 0, "所选数据库不是兼容的 Clarora 资料库");
        // Old RN libraries do not have the later practice/audio note columns.
        // Select the intersection and fill the omitted optional columns with
        // their migration default instead of failing the whole import.
        let available: BTreeSet<String> = {
            let mut statement = source.prepare(&format!("PRAGMA table_info({table})"))?;
            statement
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<rusqlite::Result<_>>()?
        };
        let selected: Vec<&str> = columns
            .iter()
            .copied()
            .filter(|column| available.contains(*column))
            .collect();
        ensure!(!selected.is_empty(), "所选数据库表结构无效：{table}");
        let mut rows = crate::data::query_rows(
            &source,
            &format!("SELECT {} FROM {table}", selected.join(",")),
            &[],
        )?;
        for row in &mut rows {
            for column in columns {
                if !row.contains_key(*column) {
                    row.insert((*column).into(), json!(""));
                }
            }
        }
        data.insert(table.to_string(), rows);
    }
    source.execute_batch("ROLLBACK")?;
    let stage = lib.root.join("media").join(format!("imported-{}", id()));
    fs::create_dir_all(&stage)?;
    let mut paths: HashMap<String, String> = HashMap::new();
    let mut adopted: Vec<PathBuf> = Vec::new();
    let result = (|| {
        // Legacy SQLite stores note images relative to its own library root.
        if let Some(root) = path.parent() {
            crate::focus_notes::absolutize_images(&mut data, root)?;
        }
        map_media(&mut data, |uri| {
            if let Some(path) = paths.get(uri) {
                return Ok(path.clone());
            }
            let original = if uri.starts_with("file:") {
                url::Url::parse(uri)?
                    .to_file_path()
                    .map_err(|_| anyhow::anyhow!("附件路径无效"))?
            } else {
                PathBuf::from(uri)
            };
            ensure!(
                original.is_absolute() && original.is_file(),
                "原库附件不存在，未导入"
            );
            let ext = original
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("bin");
            ensure!(
                ext.chars().all(|c| c.is_ascii_alphanumeric()) && ext.len() <= 15,
                "附件扩展名无效"
            );
            let target = stage.join(format!("{}.{}", id(), ext));
            fs::copy(&original, &target)?;
            adopted.push(target.clone());
            let path = target.to_string_lossy().to_string();
            paths.insert(uri.into(), path.clone());
            Ok(path)
        })?;
        if adopted.is_empty() {
            merge(lib, &data)
        } else {
            let changes = adopted
                .iter()
                .map(|path| crate::backup::local_commit::FileChange {
                    kind: crate::backup::local_commit::Kind::Adopt,
                    target: path.clone(),
                    staged: None,
                    had_target: false,
                })
                .collect();
            let mut imported = 0usize;
            crate::backup::local_commit::commit(&lib.root, changes, |tx| {
                imported = merge_with_tx(lib, &data, tx)?;
                Ok(())
            })?;
            prune_stage(lib, &stage);
            Ok(imported)
        }
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}
