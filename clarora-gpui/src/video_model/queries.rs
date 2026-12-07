//! Video model projections, target tokens, download installation, and progress keys.
use super::*;

/// True when this library came through the one-time legacy migration.
pub fn has_legacy_migration(lib: &Library) -> bool {
    !lib.setting(MIGRATION_KEY).unwrap_or_default().is_empty()
}

pub(super) fn ensure_columns(db: &rusqlite::Connection) -> Result<()> {
    for (table, column, kind) in [
        ("video_favorites", "legacy_id", "TEXT"),
        ("video_favorites", "origin_json", "TEXT"),
        ("video_favorites", "series_json", "TEXT"),
    ] {
        let has = {
            let mut statement = db.prepare(&format!("PRAGMA table_info({table})"))?;
            statement
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .iter()
                .any(|name| name == column)
        };
        if !has {
            db.execute(
                &format!("ALTER TABLE {table} ADD COLUMN {column} {kind}"),
                [],
            )?;
        }
    }
    db.execute_batch(
        "DROP INDEX IF EXISTS video_locations_path;
         CREATE INDEX IF NOT EXISTS video_locations_device_path ON video_locations(device_path);",
    )?;
    Ok(())
}

/// Read-only `Collection` projection from the typed graph after B2 migration.
/// Legacy IDs are retained for progress/QA compatibility until B4's v2 keys.
pub fn projection(lib: &Library) -> Result<Option<Collection>> {
    if !has_legacy_migration(lib) {
        return Ok(None);
    }
    let db = lib.db()?;
    ensure_columns(&db)?;
    let mut collection = Collection::default();
    let mut favorites = db.prepare(
        "SELECT favorite_id, legacy_id, origin_json, series_json, title FROM video_favorites ORDER BY created_ms, favorite_id",
    )?;
    let mut rows = favorites.query([])?;
    while let Some(row) = rows.next()? {
        let favorite: String = row.get(0)?;
        let legacy_id: String = row
            .get::<_, Option<String>>(1)?
            .unwrap_or_else(|| favorite.clone());
        let mut origin: Option<Origin> = row
            .get::<_, Option<String>>(2)?
            .map(|raw| serde_json::from_str(&raw))
            .transpose()?;
        let mut series: Option<bilibili::Series> = row
            .get::<_, Option<String>>(3)?
            .map(|raw| serde_json::from_str(&raw))
            .transpose()?;
        let title: String = row.get(4)?;
        let group: String = db
            .query_row(
                "SELECT group_name FROM video_favorite_groups WHERE favorite_id=?",
                params![favorite],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_default();
        let keep_local: bool = db
            .query_row(
                "SELECT retention FROM video_instances i JOIN video_favorite_parts b ON b.instance_id=i.instance_id WHERE b.favorite_id=? LIMIT 1",
                params![favorite],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .is_some_and(|retention| retention == "protected");
        if let Some(series) = &mut series {
            for part in &mut series.parts {
                let part_key = PartKey::BilibiliPart(part.number);
                if let Some(path) = location_for_binding(&db, &favorite, &part_key)? {
                    part.path = Some(path);
                }
            }
            if let Some(current) = db
                .query_row(
                    "SELECT active_part_key FROM video_device_state WHERE singleton=1 AND active_favorite_id=?",
                    params![favorite],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten()
                .and_then(|key| PartKey::parse(&key).ok())
                .and_then(|key| match key {
                    PartKey::BilibiliPart(n) => (n as usize).checked_sub(1),
                    _ => None,
                })
            {
                series.current = Some(current);
            }
        }
        let path = if let Some(series) = &series {
            series
                .parts
                .get(series.current.unwrap_or(series.requested))
                .and_then(|part| part.path.clone())
                .unwrap_or_default()
        } else {
            let part = part_for(origin.as_ref(), None, 0);
            location_for_binding(&db, &favorite, &part)?
                .or_else(|| {
                    db.query_row(
                        "SELECT l.device_path FROM video_favorite_parts b JOIN video_locations l ON l.instance_id=b.instance_id WHERE b.favorite_id=? ORDER BY l.available DESC, b.ord LIMIT 1",
                        params![favorite],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()
                    .ok()
                    .flatten()
                    .map(PathBuf::from)
                })
                .unwrap_or_default()
        };
        if origin.is_none() {
            origin = series
                .as_ref()
                .and_then(|series| {
                    let index = series.current.unwrap_or(series.requested);
                    Origin::from_bilibili_series(series, index).ok()
                })
                .or_else(|| Origin::from_cached_path(&path));
        }
        let path = if path.as_os_str().is_empty() {
            origin
                .as_ref()
                .and_then(|origin| origin.restore_path(lib).ok())
                .unwrap_or_else(|| {
                    lib.root
                        .join("downloads")
                        .join("unbound")
                        .join(format!("{favorite}.mp4"))
                })
        } else {
            path
        };
        collection.items.push(Video {
            id: legacy_id,
            path,
            title,
            series,
            origin,
            keep_local,
            group,
        });
    }
    let selected_favorite: Option<String> = db
        .query_row(
            "SELECT active_favorite_id FROM video_device_state WHERE singleton=1",
            [],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten();
    collection.selected = if let Some(favorite) = selected_favorite {
        db.query_row(
            "SELECT legacy_id FROM video_favorites WHERE favorite_id=?",
            params![favorite],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .map(|legacy| legacy.unwrap_or(favorite))
    } else {
        None
    };
    let groups = lib.setting("video_groups_v1")?;
    if !groups.is_empty()
        && let Ok(value) = serde_json::from_str::<Value>(&groups)
        && let Some(names) = value["names"].as_array()
    {
        collection.groups = names
            .iter()
            .filter_map(|name| name.as_str().map(str::to_owned))
            .collect();
    }
    Ok(Some(collection))
}

pub(crate) fn referenced_locations(lib: &Library) -> Result<Vec<PathBuf>> {
    let db = lib.db()?;
    let mut statement = db.prepare(
        "SELECT device_path FROM video_locations
         WHERE instance_id IN (
             SELECT instance_id FROM video_favorite_parts
             UNION SELECT active_instance_id FROM video_device_state WHERE singleton=1
         )",
    )?;
    Ok(statement
        .query_map([], |row| row.get::<_, String>(0).map(PathBuf::from))?
        .collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn mark_location_missing(lib: &Library, path: &Path, normalized: &Path) -> Result<()> {
    let db = lib.db()?;
    let match_path = if cfg!(windows) {
        "device_path COLLATE NOCASE IN (?1, ?2)"
    } else {
        "device_path IN (?1, ?2)"
    };
    db.execute(
        &format!(
            "UPDATE video_locations SET available=0,verified=0,updated_ms=?3 WHERE {match_path}"
        ),
        params![
            path.to_string_lossy(),
            normalized.to_string_lossy(),
            chrono::Utc::now().timestamp_millis()
        ],
    )?;
    Ok(())
}

pub(super) fn location_for_binding(
    db: &rusqlite::Connection,
    favorite: &str,
    part: &PartKey,
) -> Result<Option<PathBuf>> {
    db.query_row(
        "SELECT l.device_path FROM video_favorite_parts b JOIN video_locations l ON l.instance_id=b.instance_id WHERE b.favorite_id=? AND b.part_key=? ORDER BY l.available DESC, l.verified DESC, l.updated_ms DESC LIMIT 1",
        params![favorite, part.as_str()],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .map(|path| path.map(PathBuf::from))
    .map_err(Into::into)
}

/// Read the typed graph for review fixtures and the future projection.
pub fn graph(lib: &Library) -> Result<Value> {
    let db = lib.db()?;
    Ok(json!({
        "origins": table_rows(&db, "SELECT platform, work_id FROM video_origins ORDER BY platform, work_id", &["platform","work_id"])?,
        "parts": table_rows(&db, "SELECT platform, work_id, part_key, title, ord FROM video_parts ORDER BY platform, work_id, ord", &["platform","work_id","part_key","title","ord"])?,
        "instances": table_rows(&db, "SELECT instance_id, platform, work_id, part_key, expected_sha256, expected_length, retention, provenance FROM video_instances ORDER BY instance_id", &["instance_id","platform","work_id","part_key","expected_sha256","expected_length","retention","provenance"])?,
        "favorites": table_rows(&db, "SELECT favorite_id, platform, work_id, title FROM video_favorites ORDER BY favorite_id", &["favorite_id","platform","work_id","title"])?,
        "bindings": table_rows(&db, "SELECT favorite_id, part_key, instance_id, label, ord FROM video_favorite_parts ORDER BY favorite_id, ord", &["favorite_id","part_key","instance_id","label","ord"])?,
        "device": table_rows(&db, "SELECT device_id, active_favorite_id, active_part_key, active_instance_id, player_revision FROM video_device_state WHERE singleton=1", &["device_id","active_favorite_id","active_part_key","active_instance_id","player_revision"])?,
        "locations": table_rows(&db, "SELECT location_id, instance_id, device_path, file_sha256, length, available, verified FROM video_locations ORDER BY instance_id", &["location_id","instance_id","device_path","file_sha256","length","available","verified"])?,
        "unresolved": table_rows(&db, "SELECT import_namespace, kind, legacy_key, raw_sha256, candidate, error_code FROM video_legacy_unresolved ORDER BY import_namespace, kind, legacy_key", &["import_namespace","kind","legacy_key","raw_sha256","candidate","error_code"])?,
    }))
}

/// Resolve an instance UUID for a currently projected media path, preferring the
/// active device binding. Used by B3 before falling back to legacy path keys.
pub fn instance_for_path_in(db: &rusqlite::Connection, path: &Path) -> Result<Option<String>> {
    let normalized = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if let Some(instance) = db
        .query_row(
            "SELECT instance_id FROM video_locations WHERE device_path=? ORDER BY verified DESC, updated_ms DESC LIMIT 1",
            params![normalized.to_string_lossy()],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    {
        return Ok(Some(instance));
    }
    Ok(None)
}

pub fn instance_for_path(lib: &Library, path: &Path) -> Result<Option<String>> {
    let db = lib.db()?;
    let normalized = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if let Some(instance) = instance_for_path_in(&db, path)? {
        return Ok(Some(instance));
    }
    if let Some(instance) = db
        .query_row(
            "SELECT instance_id FROM video_locations WHERE device_path=? ORDER BY verified DESC, updated_ms DESC LIMIT 1",
            params![normalized.to_string_lossy()],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    {
        return Ok(Some(instance));
    }
    let Some(favorite_id) = db
        .query_row(
            "SELECT active_favorite_id FROM video_device_state WHERE singleton=1 AND active_favorite_id IS NOT NULL",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let settings = Collection::saved_settings(&db)?;
    let Some(collection) = Collection::from_settings(&settings)? else {
        return Ok(None);
    };
    let Some(video) = collection.items.iter().find(|video| {
        video
            .path
            .canonicalize()
            .unwrap_or_else(|_| video.path.clone())
            == normalized
            || video.series.as_ref().is_some_and(|series| {
                series.parts.iter().any(|part| {
                    part.path.as_ref().is_some_and(|part| {
                        part.canonicalize().unwrap_or_else(|_| part.clone()) == normalized
                    })
                })
            })
    }) else {
        return Ok(None);
    };
    let part = if let Some(series) = &video.series {
        let index = series
            .parts
            .iter()
            .position(|part| {
                part.path.as_ref().is_some_and(|path| {
                    path.canonicalize().unwrap_or_else(|_| path.clone()) == normalized
                })
            })
            .or(series.current)
            .unwrap_or(0);
        part_for(video.origin.as_ref(), Some(series), index)
    } else {
        part_for(video.origin.as_ref(), None, 0)
    };
    db.query_row(
        "SELECT instance_id FROM video_favorite_parts WHERE favorite_id=? AND part_key=? LIMIT 1",
        params![favorite_id, part.as_str()],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .map_err(Into::into)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TargetToken {
    pub favorite_id: String,
    pub part: PartKey,
    pub instance_id: String,
    pub binding_revision: String,
}

/// Fixed task target captured before a download/subtitle/translation task.
pub fn target_token(
    lib: &Library,
    favorite_id: &str,
    part: &PartKey,
) -> Result<Option<TargetToken>> {
    let db = lib.db()?;
    target_token_in(&db, favorite_id, part)
}

pub(crate) fn target_token_in(
    db: &rusqlite::Connection,
    favorite_id: &str,
    part: &PartKey,
) -> Result<Option<TargetToken>> {
    db.query_row(
        "SELECT instance_id, binding_revision FROM video_favorite_parts WHERE favorite_id=? AND part_key=? ORDER BY rowid DESC LIMIT 1",
        params![favorite_uuid(favorite_id), part.as_str()],
        |row| {
            Ok(TargetToken {
                favorite_id: favorite_uuid(favorite_id),
                part: part.clone(),
                instance_id: row.get(0)?,
                binding_revision: row.get(1)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

/// Capture the typed target for a concrete media path before starting a job.
pub fn target_for_path(
    lib: &Library,
    favorite_id: &str,
    path: &Path,
) -> Result<Option<TargetToken>> {
    let db = lib.db()?;
    let normalized = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let row = db
        .query_row(
            "SELECT b.part_key, b.instance_id, b.binding_revision FROM video_locations l JOIN video_favorite_parts b ON b.instance_id=l.instance_id WHERE b.favorite_id=? AND l.device_path=? LIMIT 1",
            params![favorite_uuid(favorite_id), normalized.to_string_lossy()],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
        )
        .optional()?;
    let Some((part, instance_id, binding_revision)) = row else {
        return Ok(None);
    };
    Ok(Some(TargetToken {
        favorite_id: favorite_uuid(favorite_id),
        part: PartKey::parse(&part)?,
        instance_id,
        binding_revision,
    }))
}

/// Ensure a favorite part has a typed binding before a background task starts.
/// Undownloaded Bilibili parts still get a stable empty slot, so the task cannot
/// fall back to writing by `Series.base` or current selection.
pub fn ensure_target_slot(
    lib: &Library,
    favorite_id: &str,
    part: &PartKey,
    slot_path: &Path,
) -> Result<TargetToken, String> {
    let favorite = favorite_uuid(favorite_id);
    let db = lib.db().map_err(|error| error.to_string())?;
    let tx = rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
        .map_err(|error| error.to_string())?;
    if let Some(token) = target_token_in(&tx, &favorite, part).map_err(|error| error.to_string())? {
        tx.commit().map_err(|error| error.to_string())?;
        return Ok(token);
    }
    let (platform, work_id, title): (Option<String>, Option<String>, String) = tx
        .query_row(
            "SELECT platform, work_id, COALESCE(
                (SELECT title FROM video_parts p WHERE p.platform=video_favorites.platform AND p.work_id=video_favorites.work_id AND p.part_key=? LIMIT 1),
                ''
            ) FROM video_favorites WHERE favorite_id=?",
            params![part.as_str(), favorite],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "TASK_TARGET_NOT_READY".to_string())?;
    let origin_part = match (&platform, &work_id) {
        (Some(platform), Some(work_id)) => Some(OriginPart {
            origin: OriginKey {
                platform: platform.clone(),
                work_id: work_id.clone(),
            },
            part: part.clone(),
        }),
        _ => None,
    };
    if let Some(origin_part) = &origin_part {
        insert_part(
            &tx,
            &origin_part.origin,
            &origin_part.part,
            &title,
            match part {
                PartKey::BilibiliPart(number) => *number,
                _ => 0,
            },
        )
        .map_err(|error| error.to_string())?;
    }
    let discriminator = format!("slot:{}", slot_path.to_string_lossy());
    let instance_id = stable_instance_id(&favorite, part, &discriminator);
    insert_instance(
        &tx,
        &MediaInstance {
            instance_id: instance_id.clone(),
            origin_part,
            expected_sha256: None,
            expected_length: None,
            retention: "redownloadable".into(),
            provenance: "target_slot".into(),
            attachment_id: None,
            locator_id: None,
        },
    )
    .map_err(|error| error.to_string())?;
    tx.execute(
        "INSERT OR IGNORE INTO video_favorite_parts(favorite_id, part_key, instance_id, label, ord, binding_revision) VALUES(?,?,?,?,?,?)",
        params![favorite, part.as_str(), instance_id, title, 0, legacy_revision()],
    )
    .map_err(|error| error.to_string())?;
    let token = target_token_in(&tx, &favorite, part)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "TASK_TARGET_NOT_READY".to_string())?;
    tx.commit().map_err(|error| error.to_string())?;
    Ok(token)
}

/// TOCTOU-safe completion check for a background task.
pub fn target_is_current(lib: &Library, expected: &TargetToken) -> bool {
    matches!(
        target_token(lib, &expected.favorite_id, &expected.part),
        Ok(Some(actual)) if &actual == expected
    )
}

/// Install a completed download into the exact instance captured by TargetToken.
pub fn install_download(lib: &Library, expected: &TargetToken, path: &Path) -> Result<bool> {
    install_download_at(lib, expected, path, None)
}

/// Install a completed download and atomically publish it at `slot` after all
/// target/conflict/digest checks pass. The file is never moved before validation.
pub fn install_download_at(
    lib: &Library,
    expected: &TargetToken,
    source: &Path,
    slot: Option<&Path>,
) -> Result<bool> {
    let db = lib.db()?;
    let canonical = source
        .canonicalize()
        .unwrap_or_else(|_| source.to_path_buf());
    let destination = slot.unwrap_or(source).to_path_buf();
    let mut destination = match (destination.parent(), destination.file_name()) {
        (Some(parent), Some(name)) => parent
            .canonicalize()
            .map(|parent| parent.join(name))
            .unwrap_or_else(|_| destination.clone()),
        _ => destination.clone(),
    };
    let digest = digest_file(&canonical);
    let tx = rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)?;
    let current = target_token_in(&tx, &expected.favorite_id, &expected.part)?;
    if current.as_ref() != Some(expected) {
        return Ok(false);
    }
    let Some((sha256, length, _verified)) = digest
        .as_ref()
        .map(|(sha, length)| (Some(sha.clone()), Some(*length), 1_u8))
    else {
        return Ok(false);
    };
    let occupied = {
        let mut statement = tx.prepare(
            "SELECT instance_id FROM video_locations WHERE device_path=? AND instance_id<>?",
        )?;
        statement
            .query_map(
                params![destination.to_string_lossy(), expected.instance_id],
                |row| row.get::<_, String>(0),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for other in occupied {
        let bound: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM video_favorite_parts WHERE instance_id=?)",
            params![other],
            |row| row.get(0),
        )?;
        if bound {
            return Ok(false);
        }
        tx.execute(
            "DELETE FROM video_locations WHERE device_path=? AND instance_id=?",
            params![destination.to_string_lossy(), other],
        )?;
    }
    let (expected_sha, expected_length): (Option<String>, Option<i64>) = tx.query_row(
        "SELECT expected_sha256, expected_length FROM video_instances WHERE instance_id=?",
        params![expected.instance_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if let Some(expected_sha) = expected_sha
        && expected_sha != sha256.as_deref().unwrap_or_default()
    {
        return Ok(false);
    }
    if let Some(expected_length) = expected_length
        && expected_length as u64 != length.unwrap_or_default()
    {
        return Ok(false);
    }
    // Publish the verified bytes only after every check has passed. On Unix
    // rename replaces the destination atomically; Windows needs the old slot
    // removed first because it cannot replace a live file.
    if canonical != destination {
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
            if let Some(name) = destination.file_name()
                && let Ok(parent) = parent.canonicalize()
            {
                destination = parent.join(name);
            }
        }
        #[cfg(windows)]
        let backup = if destination.exists() {
            let backup = destination.with_file_name(format!(".backup-{}", Uuid::new_v4()));
            std::fs::rename(&destination, &backup)?;
            Some(backup)
        } else {
            None
        };
        if let Err(_rename_error) = std::fs::rename(&canonical, &destination) {
            // Cross-device fallback: copy next to the destination, then publish
            // by a same-directory rename so readers never see a partial file.
            #[cfg(unix)]
            if _rename_error.raw_os_error() == Some(18) {
                let temporary = destination.with_file_name(format!(".incoming-{}", Uuid::new_v4()));
                let published = std::fs::copy(&canonical, &temporary)
                    .and_then(|_| std::fs::rename(&temporary, &destination));
                if let Err(error) = published {
                    let _ = std::fs::remove_file(&temporary);
                    return Err(error.into());
                }
                let _ = std::fs::remove_file(&canonical);
            } else {
                return Err(_rename_error.into());
            }
            #[cfg(windows)]
            {
                let temporary = destination.with_file_name(format!(".incoming-{}", Uuid::new_v4()));
                let published = std::fs::copy(&canonical, &temporary)
                    .and_then(|_| std::fs::rename(&temporary, &destination));
                if let Err(error) = published {
                    let _ = std::fs::remove_file(&temporary);
                    if let Some(backup) = &backup {
                        let _ = std::fs::rename(backup, &destination);
                    }
                    return Err(error.into());
                }
                let _ = std::fs::remove_file(&canonical);
                #[cfg(windows)]
                if let Some(backup) = &backup {
                    let _ = std::fs::remove_file(backup);
                }
            }
            #[cfg(not(any(unix, windows)))]
            {
                return Err(_rename_error.into());
            }
        }
        #[cfg(windows)]
        if let Some(backup) = &backup {
            let _ = std::fs::remove_file(backup);
        }
    }
    // Record the first observed byte promise on the typed instance; later
    // completions must match it.
    tx.execute(
        "UPDATE video_instances SET expected_sha256=COALESCE(expected_sha256,?), expected_length=COALESCE(expected_length,?), attachment_id=COALESCE(attachment_id,?) WHERE instance_id=?",
        params![sha256, length, sha256, expected.instance_id],
    )?;
    tx.execute(
        "DELETE FROM video_locations WHERE instance_id=?",
        params![expected.instance_id],
    )?;
    let location_id = Uuid::new_v5(
        &NS_LEGACY_INSTANCE,
        format!(
            "location\0{}\0{}",
            expected.instance_id,
            destination.to_string_lossy()
        )
        .as_bytes(),
    )
    .to_string();
    tx.execute(
        "INSERT INTO video_locations(location_id, instance_id, device_path, file_sha256, length, available, verified, updated_ms) VALUES(?,?,?,?,?,?,?,?)",
        params![location_id, expected.instance_id, destination.to_string_lossy(), sha256, length, 1_u8, 1_u8, now_ms()],
    )?;
    tx.commit()?;
    Ok(true)
}

/// Versioned playback key for the current projection. The legacy `v:` key is
/// kept as a compatibility alias until Phase C.
pub fn progress_key_for_path(
    lib: &Library,
    collection: &Collection,
    path: &Path,
) -> Result<Option<String>> {
    let active = active_favorite_legacy(lib)?;
    let selected = collection.selected.as_deref();
    let Some(video) = collection
        .items
        .iter()
        .filter(|video| video.contains(path))
        .min_by_key(|video| {
            if Some(video.id.as_str()) == active.as_deref() {
                0
            } else if Some(video.id.as_str()) == selected {
                1
            } else {
                2
            }
        })
    else {
        return Ok(None);
    };
    progress_key_for_video(lib, video, path)
}

fn active_favorite_legacy(lib: &Library) -> Result<Option<String>> {
    let db = lib.db()?;
    let active: Option<String> = db
        .query_row(
            "SELECT active_favorite_id FROM video_device_state WHERE singleton=1",
            [],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let Some(favorite) = active else {
        return Ok(None);
    };
    Ok(db
        .query_row(
            "SELECT legacy_id FROM video_favorites WHERE favorite_id=?",
            params![favorite],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .map(|legacy| legacy.unwrap_or(favorite)))
}

pub fn progress_key_for_video(lib: &Library, video: &Video, path: &Path) -> Result<Option<String>> {
    let normalized = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let part = if let Some(series) = &video.series {
        let index = series
            .parts
            .iter()
            .position(|part| {
                part.path.as_ref().is_some_and(|part| {
                    part.canonicalize().unwrap_or_else(|_| part.clone()) == normalized
                })
            })
            .or(series.current)
            .unwrap_or(0);
        part_for(video.origin.as_ref(), Some(series), index)
    } else {
        part_for(video.origin.as_ref(), None, 0)
    };
    let Some(token) = target_token(lib, &video.id, &part)? else {
        return Ok(None);
    };
    Ok(Some(format!(
        "vp:v2:{}:{}:{}",
        favorite_uuid(&video.id),
        part,
        token.instance_id
    )))
}

/// Versioned parts-anchor key for a series/favorite.
pub fn parts_key_for_series(collection: &Collection, series: &bilibili::Series) -> Option<String> {
    let selected = collection.selected.as_deref();
    let video = collection
        .items
        .iter()
        .filter(|video| {
            video
                .series
                .as_ref()
                .is_some_and(|old| old.base == series.base)
        })
        .min_by_key(|video| usize::from(Some(video.id.as_str()) != selected))?;
    Some(format!("parts:v2:{}", favorite_uuid(&video.id)))
}

/// Same as `parts_key_for_series`, but prefers the active device favorite.
pub fn parts_key_for_series_lib(
    lib: &Library,
    collection: &Collection,
    series: &bilibili::Series,
) -> Result<Option<String>> {
    let active = active_favorite_legacy(lib)?;
    let selected = collection.selected.as_deref();
    let video = collection
        .items
        .iter()
        .filter(|video| {
            video
                .series
                .as_ref()
                .is_some_and(|old| old.base == series.base)
        })
        .min_by_key(|video| {
            if Some(video.id.as_str()) == selected {
                0
            } else if Some(video.id.as_str()) == active.as_deref() {
                1
            } else {
                2
            }
        });
    Ok(video.map(|video| format!("parts:v2:{}", favorite_uuid(&video.id))))
}

/// Persist the local active playback target. UI write-back and automatic play
/// compare this token instead of the current `Series.base` or selected index.
pub fn record_active(lib: &Library, favorite_id: &str, path: &Path) -> Result<()> {
    let favorite = favorite_uuid(favorite_id);
    let normalized = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let db = lib.db()?;
    let row = db
        .query_row(
            "SELECT b.part_key, b.instance_id FROM video_locations l JOIN video_favorite_parts b ON b.instance_id=l.instance_id WHERE b.favorite_id=? AND l.device_path IN (?,?) ORDER BY l.available DESC, l.verified DESC, l.updated_ms DESC LIMIT 1",
            params![favorite, path.to_string_lossy(), normalized.to_string_lossy()],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;
    let Some((part, instance)) = row else {
        return Ok(());
    };
    let part = PartKey::parse(&part)?;
    db.execute(
        "INSERT INTO video_device_state(singleton, device_id, active_favorite_id, active_part_key, active_instance_id, player_revision, updated_ms)
         SELECT 1, device_id, ?, ?, ?, 0, ? FROM cloud_sync_identity WHERE singleton=1
         ON CONFLICT(singleton) DO UPDATE SET active_favorite_id=excluded.active_favorite_id, active_part_key=excluded.active_part_key, active_instance_id=excluded.active_instance_id, player_revision=video_device_state.player_revision+1, updated_ms=excluded.updated_ms",
        params![favorite, part.as_str(), instance, now_ms()],
    )?;
    Ok(())
}

/// Subtitle/material identity for a media path once B1 has an instance row.
pub fn instance_identity_in(db: &rusqlite::Connection, path: &Path) -> Result<Option<String>> {
    Ok(instance_for_path_in(db, path)?
        .map(|instance| format!("video_subtitles_instance_{instance}")))
}

pub fn instance_identity(lib: &Library, path: &Path) -> Result<Option<String>> {
    Ok(
        instance_for_path(lib, path)?
            .map(|instance| format!("video_subtitles_instance_{instance}")),
    )
}

/// Test helper: force migration and return the graph.
pub fn force_graph(lib: &Library) -> Result<Value> {
    migrate(lib, true)?;
    graph(lib)
}
