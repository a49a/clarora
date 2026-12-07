//! Legacy video collection migration and SQLite graph synchronization.
use super::*;

/// Materialize one legacy `Video` plus all cached series parts into typed rows.
fn migrate_video(
    tx: &rusqlite::Connection,
    video: &Video,
    selected: bool,
    counts: &mut MigrationReport,
) -> Result<()> {
    let favorite_id = favorite_uuid(&video.id);
    let (origin_key, _) = source_of(video);
    let created_ms = now_ms();
    if let Some(origin) = &origin_key {
        insert_origin(tx, origin)?;
    }
    tx.execute(
        "INSERT OR IGNORE INTO video_favorites(favorite_id, legacy_id, origin_json, series_json, platform, work_id, merge_class, title, created_revision, created_ms) VALUES(?,?,?,?,?,?,?,?,?,?)",
        params![
            favorite_id,
            video.id,
            video.origin.as_ref().map(serde_json::to_string).transpose()?,
            video.series.as_ref().map(serde_json::to_string).transpose()?,
            origin_key.as_ref().map(|o| o.platform.clone()),
            origin_key.as_ref().map(|o| o.work_id.clone()),
            "auto",
            video.title,
            legacy_revision(),
            created_ms,
        ],
    )?;
    counts.favorites += 1;
    if !video.group.is_empty() {
        tx.execute(
            "INSERT OR IGNORE INTO video_favorite_groups(favorite_id, group_name) VALUES(?,?)",
            params![favorite_id, video.group],
        )?;
    }
    let mut bind_part = |part: PartKey, path: &Path, title: &str, order: u32| -> Result<String> {
        match &part {
            PartKey::BilibiliPart(n) | PartKey::MediaIndex(n) if *n == 0 => {
                anyhow::bail!("分P序号为0");
            }
            _ => {}
        }
        let digest = digest_file(path);
        let (sha256, length) = match &digest {
            Some((sha, len)) => (Some(sha.clone()), Some(*len)),
            None => (None, None),
        };
        let origin_part = origin_key.as_ref().map(|origin| OriginPart {
            origin: origin.clone(),
            part: part.clone(),
        });
        let discriminator = sha256
            .clone()
            .or_else(|| {
                origin_part.as_ref().map(|o| {
                    format!(
                        "origin:{}:{}:{}",
                        o.origin.platform, o.origin.work_id, o.part
                    )
                })
            })
            .unwrap_or_else(|| {
                let meta = std::fs::metadata(path).ok();
                format!(
                    "slot:{}:{}:{}",
                    path.to_string_lossy(),
                    meta.as_ref().map_or(0, std::fs::Metadata::len),
                    meta.and_then(|m| m.modified().ok())
                        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_millis())
                )
            });
        let instance_id = stable_instance_id(&favorite_id, &part, &discriminator);
        if let Some(origin) = &origin_key {
            insert_part(tx, origin, &part, title, order)?;
        }
        let verified = crate::video_source::Origin::read_sidecar(path).is_some();
        insert_instance(
            tx,
            &MediaInstance {
                instance_id: instance_id.clone(),
                origin_part,
                expected_sha256: sha256,
                expected_length: length,
                retention: if video.keep_local {
                    "protected".into()
                } else {
                    "redownloadable".into()
                },
                provenance: if verified {
                    "verified_legacy_download".into()
                } else {
                    "user_association".into()
                },
                attachment_id: digest.as_ref().map(|(sha, _)| sha.clone()),
                locator_id: None,
            },
        )?;
        counts.instances += 1;
        tx.execute(
            "INSERT OR IGNORE INTO video_favorite_parts(favorite_id, part_key, instance_id, label, ord, binding_revision) VALUES(?,?,?,?,?,?)",
            params![favorite_id, part.as_str(), instance_id, title, order, legacy_revision()],
        )?;
        let location_path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let location_id = Uuid::new_v5(
            &NS_LEGACY_INSTANCE,
            format!(
                "location\0{instance_id}\0{}",
                location_path.to_string_lossy()
            )
            .as_bytes(),
        )
        .to_string();
        tx.execute(
            "INSERT OR IGNORE INTO video_locations(location_id, instance_id, device_path, file_sha256, length, available, verified, updated_ms) VALUES(?,?,?,?,?,?,?,?)",
            params![
                location_id,
                instance_id,
                location_path.to_string_lossy(),
                digest.as_ref().map(|(sha, _)| sha.clone()),
                length,
                u8::from(path.is_file()),
                u8::from(verified),
                now_ms(),
            ],
        )?;
        counts.bindings += 1;
        Ok(instance_id)
    };
    let mut active_instance = None;
    if let Some(series) = &video.series {
        for (index, part) in series.parts.iter().enumerate() {
            let Some(path) = &part.path else { continue };
            let part_key = PartKey::BilibiliPart(part.number);
            let instance = bind_part(part_key.clone(), path, &part.title, index as u32)?;
            let current = series.current.unwrap_or(series.requested);
            if current == index {
                active_instance = Some((part_key, instance));
            }
        }
    } else {
        let part_key = part_for(video.origin.as_ref(), None, 0);
        active_instance = Some((
            part_key.clone(),
            bind_part(part_key, &video.path, &video.title, 0)?,
        ));
    }
    if selected && let Some((part, instance)) = active_instance {
        let device = device_id(tx)?;
        tx.execute(
            "INSERT INTO video_device_state(singleton, device_id, active_favorite_id, active_part_key, active_instance_id, player_revision, updated_ms) VALUES(1,?,?,?,?,0,?)
             ON CONFLICT(singleton) DO UPDATE SET device_id=excluded.device_id, active_favorite_id=excluded.active_favorite_id, active_part_key=excluded.active_part_key, active_instance_id=excluded.active_instance_id, updated_ms=excluded.updated_ms",
            params![device, favorite_id, part.as_str(), instance, created_ms],
        )?;
    }
    Ok(())
}

pub(super) fn device_id(tx: &rusqlite::Connection) -> Result<String> {
    tx.query_row(
        "SELECT device_id FROM cloud_sync_identity WHERE singleton=1",
        [],
        |row| row.get(0),
    )
    .optional()?
    .context("设备身份缺失")
}

/// Parse legacy favorites without `Collection::validate`: migration must be
/// able to repair/represent old libraries that violate current uniqueness
/// rules (e.g. two favorites sharing one legacy path).
pub(super) fn legacy_collection(
    settings: &std::collections::BTreeMap<String, String>,
) -> Result<Option<Collection>> {
    let Some(raw) = settings
        .get("video_favorites_v1")
        .filter(|raw| !raw.is_empty())
    else {
        return Ok(None);
    };
    let mut collection: Collection =
        serde_json::from_str(raw).context("视频收藏数据损坏，请保留资料目录后修复")?;
    if let Some(groups) = settings
        .get("video_groups_v1")
        .filter(|value| !value.is_empty())
        && let Ok(value) = serde_json::from_str::<Value>(groups)
    {
        collection.groups = value["names"]
            .as_array()
            .map(|names| {
                names
                    .iter()
                    .filter_map(|name| name.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(assignments) = value["assignments"].as_object() {
            for video in &mut collection.items {
                if let Some(group) = assignments.get(&video.id).and_then(Value::as_str) {
                    video.group = group.to_owned();
                }
            }
        }
    }
    Ok(Some(collection))
}

fn legacy_recent_collection(lib: &Library) -> Result<Option<Collection>> {
    let recent = lib.setting("recent_videos")?;
    recent_collection_from_raw(lib, &recent)
}

fn recent_collection_from_raw(lib: &Library, recent: &str) -> Result<Option<Collection>> {
    if recent.is_empty() {
        return Ok(None);
    }
    let paths: Vec<PathBuf> = serde_json::from_str(recent).context("旧视频列表损坏，未覆盖")?;
    let series = crate::bilibili::Series::load(lib).ok().flatten();
    let mut collection = Collection::default();
    for (index, path) in paths.into_iter().enumerate() {
        if !path.is_absolute() {
            continue;
        }
        let associated = series
            .as_ref()
            .filter(|series| {
                series
                    .parts
                    .iter()
                    .any(|part| part.path.as_ref().is_some_and(|part| part == &path))
            })
            .cloned();
        let title = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("旧视频 {index}"));
        collection.items.push(Video {
            id: format!("legacy-recent:{}", path.to_string_lossy()),
            path,
            title,
            series: associated,
            origin: None,
            keep_local: false,
            group: String::new(),
        });
    }
    Ok((!collection.items.is_empty()).then_some(collection))
}

/// Run the one-time legacy projection migration. `force` is for tests and
/// repair tooling; production opens skip it after `video_model_v1`.
pub fn migrate(lib: &Library, force: bool) -> Result<MigrationReport> {
    let mut report = MigrationReport::default();
    if !force && !lib.setting(MIGRATION_KEY)?.is_empty() {
        report.already_migrated = true;
        return Ok(report);
    }
    let db = lib.db()?;
    ensure_columns(&db)?;
    let initial = Collection::saved_settings(&db)?;
    let initial_collection = match legacy_collection(&initial) {
        Ok(Some(collection)) if !collection.items.is_empty() => Some(collection),
        Ok(Some(_)) | Ok(None) => match legacy_recent_collection(lib) {
            Ok(value) => value,
            Err(error) => {
                let raw = lib.setting("recent_videos").unwrap_or_default();
                let hash = hex::encode(Sha256::digest(raw.as_bytes()));
                db.execute(
                    "INSERT OR IGNORE INTO video_legacy_unresolved(import_namespace, kind, legacy_key, raw_sha256, candidate, error_code, created_ms) VALUES('phase-b', 'recent_videos', 'recent_videos', ?, '', 'BAD_RECENT_JSON', ?)",
                    params![hash, now_ms()],
                )?;
                let _ = error;
                report.unresolved += 1;
                None
            }
        },
        Err(error) => {
            let raw = initial
                .get("video_favorites_v1")
                .cloned()
                .unwrap_or_default();
            let hash = hex::encode(Sha256::digest(raw.as_bytes()));
            db.execute(
                "INSERT OR IGNORE INTO video_legacy_unresolved(import_namespace, kind, legacy_key, raw_sha256, candidate, error_code, created_ms) VALUES('phase-b', 'video_favorites', 'video_favorites_v1', ?, '', 'BAD_LEGACY_JSON', ?)",
                params![hash, now_ms()],
            )?;
            report.unresolved += 1;
            let _ = error;
            return Ok(report);
        }
    };
    if initial_collection.is_none() && !force {
        return Ok(report);
    }
    if !force {
        let checkpoint = db.query_row("PRAGMA wal_checkpoint(FULL)", [], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        if checkpoint.0 != 0 {
            anyhow::bail!("Phase B 检查点前 WAL 仍被其他连接占用");
        }
        let backup = lib.root.join("clarora.db.video-model-pre-v2");
        if !backup.exists() {
            let temporary = lib.root.join("clarora.db.video-model-pre-v2.tmp");
            fs::copy(lib.root.join("clarora.db"), &temporary)
                .context("无法保存 Phase B 升级前检查点")?;
            fs::rename(&temporary, &backup).context("无法发布 Phase B 升级前检查点")?;
        }
    }
    let tx = rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
        .context("begin immediate")?;
    if !force
        && tx
            .query_row(
                "SELECT value FROM app_settings WHERE key=?",
                params![MIGRATION_KEY],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .is_some_and(|value| !value.is_empty())
    {
        tx.commit()?;
        report.already_migrated = true;
        return Ok(report);
    }
    // Re-read under IMMEDIATE; the checkpoint is now pinned to this generation.
    let settings = Collection::saved_settings(&tx)?;
    let collection = match legacy_collection(&settings) {
        Ok(Some(collection)) if !collection.items.is_empty() => collection,
        Ok(Some(_)) | Ok(None) => {
            let recent: String = tx
                .query_row(
                    "SELECT value FROM app_settings WHERE key='recent_videos'",
                    [],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or_default();
            recent_collection_from_raw(lib, &recent)?.unwrap_or_default()
        }
        Err(error) => {
            let raw = settings
                .get("video_favorites_v1")
                .cloned()
                .unwrap_or_default();
            let hash = hex::encode(Sha256::digest(raw.as_bytes()));
            tx.execute(
                "INSERT OR IGNORE INTO video_legacy_unresolved(import_namespace, kind, legacy_key, raw_sha256, candidate, error_code, created_ms) VALUES('phase-b', 'video_favorites', 'video_favorites_v1', ?, '', 'BAD_LEGACY_JSON', ?)",
                params![hash, now_ms()],
            )?;
            tx.commit()?;
            report.unresolved += 1;
            let _ = error;
            return Ok(report);
        }
    };
    if collection.items.is_empty() && !force {
        tx.commit()?;
        return Ok(report);
    }
    for video in &collection.items {
        let selected = collection.selected.as_deref() == Some(video.id.as_str());
        migrate_video(&tx, video, selected, &mut report)?;
    }
    if let Some((table, rowid, parent, fkid)) = tx
        .query_row("PRAGMA foreign_key_check", [], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })
        .optional()?
    {
        anyhow::bail!("Phase B 迁移外键检查失败：{table} rowid={rowid} parent={parent} fk={fkid}");
    }
    migrate_legacy_subtitles(&tx, &mut report)?;
    migrate_legacy_qa(&tx, &mut report)?;
    migrate_legacy_progress(&tx, &mut report)?;
    migrate_last_video_position(&tx)?;
    tx.execute(
        "INSERT INTO app_settings(key, value) VALUES(?, '1') ON CONFLICT(key) DO UPDATE SET value='1'",
        params![MIGRATION_KEY],
    )?;
    tx.commit()?;
    Ok(report)
}

pub fn ensure_migrated(lib: &Library) -> Result<MigrationReport> {
    migrate(lib, false)
}

pub(super) fn table_rows(
    db: &rusqlite::Connection,
    sql: &str,
    columns: &[&str],
) -> Result<Vec<Value>> {
    let mut statement = db.prepare(sql)?;
    let mut rows = statement.query([])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let mut object = serde_json::Map::new();
        for (index, column) in columns.iter().enumerate() {
            let value = row.get_ref(index)?;
            let value = match value {
                rusqlite::types::ValueRef::Null => Value::Null,
                rusqlite::types::ValueRef::Integer(v) => json!(v),
                rusqlite::types::ValueRef::Real(v) => json!(v),
                rusqlite::types::ValueRef::Text(v) => json!(String::from_utf8_lossy(v)),
                rusqlite::types::ValueRef::Blob(v) => json!(hex::encode(v)),
            };
            object.insert((*column).into(), value);
        }
        out.push(Value::Object(object));
    }
    Ok(out)
}

/// Keep the typed graph in step with explicit collection writes. This is the
/// transitional B2 write-through path until Collection becomes a pure projection
/// in B4; existing favorites are not re-hashed on every UI save.
pub(crate) fn sync_in(db: &rusqlite::Connection, collection: &Collection) -> Result<()> {
    ensure_columns(db)?;
    let mut report = MigrationReport::default();
    let mut live = std::collections::BTreeSet::new();
    for video in &collection.items {
        live.insert(favorite_uuid(&video.id));
    }
    let existing: Vec<String> = {
        let mut statement = db.prepare("SELECT favorite_id FROM video_favorites")?;
        statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for favorite in existing {
        if !live.contains(&favorite) {
            let instances: Vec<String> = {
                let mut statement = db.prepare(
                    "SELECT DISTINCT instance_id FROM video_favorite_parts WHERE favorite_id=?",
                )?;
                statement
                    .query_map(params![favorite], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
            db.execute(
                "DELETE FROM video_favorites WHERE favorite_id=?",
                params![favorite],
            )?;
            db.execute(
                "UPDATE video_device_state SET active_favorite_id=NULL, active_part_key=NULL, active_instance_id=NULL WHERE active_favorite_id=?",
                params![favorite],
            )?;
            for instance in instances {
                let bound: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM video_favorite_parts WHERE instance_id=?)",
                    params![instance],
                    |row| row.get::<_, bool>(0),
                )?;
                if !bound {
                    db.execute(
                        "DELETE FROM video_locations WHERE instance_id=?",
                        params![instance],
                    )?;
                }
            }
        }
    }
    for video in &collection.items {
        let favorite_id = favorite_uuid(&video.id);
        live.insert(favorite_id.clone());
        let selected = collection.selected.as_deref() == Some(video.id.as_str());
        let exists = db
            .query_row(
                "SELECT 1 FROM video_favorites WHERE favorite_id=?",
                params![favorite_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if let Some(origin) = &source_of(video).0 {
            insert_origin(db, origin)?;
        }
        let needs_parts = exists && !favorite_has_all_parts(db, &favorite_id, video)?;
        if !exists || needs_parts {
            migrate_video(db, video, selected, &mut report).context("migrate video")?;
        }
        db.execute(
            "UPDATE video_favorites SET legacy_id=?, title=?, origin_json=?, series_json=?, platform=?, work_id=? WHERE favorite_id=?",
            params![
                video.id,
                video.title,
                video.origin.as_ref().map(serde_json::to_string).transpose()?,
                video.series.as_ref().map(serde_json::to_string).transpose()?,
                source_of(video).0.as_ref().map(|origin| origin.platform.clone()),
                source_of(video).0.as_ref().map(|origin| origin.work_id.clone()),
                favorite_id,
            ],
        ).with_context(|| format!("update favorite {} origin={:?}", favorite_id, video.origin))?;
        db.execute(
            "UPDATE video_instances SET retention=? WHERE instance_id IN (SELECT instance_id FROM video_favorite_parts WHERE favorite_id=?)",
            params![
                if video.keep_local { "protected" } else { "redownloadable" },
                favorite_id
            ],
        )?;
        db.execute(
            "DELETE FROM video_favorite_groups WHERE favorite_id=?",
            params![favorite_id],
        )
        .context("delete favorite group")?;
        if !video.group.is_empty() {
            db.execute(
                "INSERT OR IGNORE INTO video_favorite_groups(favorite_id, group_name) VALUES(?,?)",
                params![favorite_id, video.group],
            )
            .context("insert favorite group")?;
        }
        if selected {
            let part = if let Some(series) = &video.series {
                let index = series
                    .current
                    .unwrap_or(series.requested)
                    .min(series.parts.len().saturating_sub(1));
                series
                    .parts
                    .get(index)
                    .map(|part| PartKey::BilibiliPart(part.number))
                    .unwrap_or(PartKey::Single)
            } else {
                part_for(video.origin.as_ref(), None, 0)
            };
            let instance = db
                .query_row(
                    "SELECT instance_id FROM video_favorite_parts WHERE favorite_id=? AND part_key=? ORDER BY ord, part_key LIMIT 1",
                    params![favorite_id, part.as_str()],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
                .or_else(|| {
                    db.query_row(
                        "SELECT instance_id FROM video_favorite_parts WHERE favorite_id=? ORDER BY ord, part_key LIMIT 1",
                        params![favorite_id],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()
                    .ok()
                    .flatten()
                });
            if let Some(instance) = instance {
                let device = db
                    .query_row(
                        "SELECT device_id FROM cloud_sync_identity WHERE singleton=1",
                        [],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?;
                if let Some(device) = device {
                    db.execute(
                        "INSERT INTO video_device_state(singleton, device_id, active_favorite_id, active_part_key, active_instance_id, player_revision, updated_ms) VALUES(1,?,?,?,?,0,?)
                         ON CONFLICT(singleton) DO UPDATE SET active_favorite_id=excluded.active_favorite_id, active_part_key=excluded.active_part_key, active_instance_id=excluded.active_instance_id, updated_ms=excluded.updated_ms",
                        params![device, favorite_id, part.as_str(), instance, now_ms()],
                    ).context("update device state")?;
                }
            }
        }
        // Keep locations in step when the same binding was moved to a new path.
        update_locations(db, &favorite_id, video).context("update locations")?;
    }
    if collection.items.is_empty() {
        db.execute(
            "UPDATE video_device_state SET active_favorite_id=NULL, active_part_key=NULL, active_instance_id=NULL WHERE singleton=1",
            [],
        )?;
    } else {
        // A new library can use the typed projection once its favorites have no
        // ambiguous same-origin duplicates. Old ambiguous libraries keep the
        // legacy JSON path until an explicit migration resolves them.
        let ambiguous: bool = db.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM video_favorites
                WHERE platform IS NOT NULL
                GROUP BY platform, work_id
                HAVING COUNT(*) > 1
            )",
            [],
            |row| row.get(0),
        )?;
        if !ambiguous {
            db.execute(
                "INSERT INTO app_settings(key, value) VALUES(?, '1') ON CONFLICT(key) DO UPDATE SET value='1'",
                params![MIGRATION_KEY],
            )?;
        }
    }
    Ok(())
}

fn migrate_legacy_subtitles(
    tx: &rusqlite::Connection,
    _report: &mut MigrationReport,
) -> Result<()> {
    let locations: Vec<(String, String)> = {
        let mut statement = tx.prepare("SELECT instance_id, device_path FROM video_locations")?;
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (instance, path) in locations {
        let keys = [
            crate::video_subtitles::identity_key(Path::new(&path)).ok(),
            crate::video_subtitles::legacy_identity_key(Path::new(&path)).ok(),
        ];
        let value = keys.into_iter().flatten().find_map(|key| {
            tx.query_row(
                "SELECT value FROM app_settings WHERE key=?",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .filter(|value| !value.is_empty())
        });
        let Some(value) = value else {
            continue;
        };
        let new_key = format!("video_subtitles_instance_{instance}");
        tx.execute(
            "INSERT OR IGNORE INTO app_settings(key, value) VALUES(?,?)",
            params![new_key, value],
        )?;
    }
    Ok(())
}

pub(super) fn material_context_hash(page: &str, material: &str) -> String {
    hex::encode(Sha256::digest(format!("{page}:{material}").as_bytes()))
}

/// Rewrite historical QA material-context hashes to the instance-bound hashes
/// used after B3. Only contexts that can be rebuilt from a local subtitle cache
/// are touched; ambiguous records keep their original value.
fn migrate_last_video_position(tx: &rusqlite::Connection) -> Result<()> {
    let raw: String = tx
        .query_row(
            "SELECT value FROM app_settings WHERE key='last_video_position'",
            [],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or_default();
    let Ok(value) = serde_json::from_str::<Value>(&raw) else {
        return Ok(());
    };
    let Some(path) = value["path"].as_str() else {
        return Ok(());
    };
    let canonical = Path::new(path)
        .canonicalize()
        .unwrap_or_else(|_| Path::new(path).to_path_buf())
        .to_string_lossy()
        .into_owned();
    let Some((favorite, part, instance)) = tx
        .query_row(
            "SELECT b.favorite_id,b.part_key,b.instance_id FROM video_locations l JOIN video_favorite_parts b ON b.instance_id=l.instance_id WHERE l.device_path IN (?,?) ORDER BY l.available DESC LIMIT 1",
            params![path, canonical],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
        )
        .optional()?
    else {
        return Ok(());
    };
    let device: Option<String> = tx
        .query_row(
            "SELECT device_id FROM cloud_sync_identity WHERE singleton=1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(device) = device {
        tx.execute(
            "INSERT INTO video_device_state(singleton, device_id, active_favorite_id, active_part_key, active_instance_id, player_revision, updated_ms) VALUES(1,?,?,?,?,0,?)
             ON CONFLICT(singleton) DO UPDATE SET active_favorite_id=excluded.active_favorite_id, active_part_key=excluded.active_part_key, active_instance_id=excluded.active_instance_id, updated_ms=excluded.updated_ms",
            params![device, favorite, part, instance, now_ms()],
        )?;
    }
    Ok(())
}

fn migrate_legacy_qa(tx: &rusqlite::Connection, report: &mut MigrationReport) -> Result<()> {
    let locations: Vec<(String, String)> = {
        let mut statement = tx.prepare("SELECT instance_id, device_path FROM video_locations")?;
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut mapping = std::collections::HashMap::new();
    let mut ambiguous = std::collections::HashSet::new();
    for (instance, path) in locations {
        let path = Path::new(&path);
        let Some(subtitle) = crate::video_subtitles::setting_for_path(tx, path)? else {
            continue;
        };
        let Ok(cues) = std::fs::read_to_string(&subtitle).map(|raw| crate::subtitles::parse(&raw))
        else {
            report.unresolved += 1;
            continue;
        };
        if cues.is_empty() {
            continue;
        }
        let scopes = std::iter::once(crate::video_qa::Scope::All)
            .chain((0..cues.len()).map(crate::video_qa::Scope::Cue));
        for scope in scopes {
            let Ok(old) = crate::video_qa::build(path, &cues, scope, 0., "") else {
                continue;
            };
            let Ok(new) =
                crate::video_qa::build_for_instance(path, &cues, scope, 0., "", &instance)
            else {
                continue;
            };
            let old_hash = material_context_hash("video", &old.key);
            let new_hash = material_context_hash("video", &new.key);
            if ambiguous.contains(&old_hash) {
                continue;
            }
            if let Some(previous) = mapping.get(&old_hash).cloned()
                && previous != new_hash
            {
                mapping.remove(&old_hash);
                ambiguous.insert(old_hash.clone());
                report.unresolved += 1;
                tx.execute(
                    "INSERT OR IGNORE INTO video_legacy_unresolved(import_namespace, kind, legacy_key, raw_sha256, candidate, error_code, created_ms) VALUES('phase-b','qa_context',?,?,'','AMBIGUOUS_QA_CONTEXT',?)",
                    params![old_hash, hex::encode(Sha256::digest(instance.as_bytes())), now_ms()],
                )?;
            } else {
                mapping.insert(old_hash, new_hash);
            }
        }
    }
    if mapping.is_empty() {
        return Ok(());
    }
    let mut drafts = Vec::new();
    {
        let mut statement = tx.prepare("SELECT id, payload FROM ai_records WHERE kind='chat'")?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, payload) in rows {
            let Ok(mut value) = serde_json::from_str::<Value>(&payload) else {
                continue;
            };
            let Some(context) = value["context"].as_str() else {
                continue;
            };
            let Some(mapped) = mapping.get(context) else {
                continue;
            };
            value["context"] = json!(mapped);
            tx.execute(
                "UPDATE ai_records SET payload=? WHERE id=?",
                params![serde_json::to_string(&value)?, id],
            )?;
        }
    }
    for row in {
        let mut statement =
            tx.prepare("SELECT key, value FROM app_settings WHERE key LIKE 'chat_draft_%'")?;
        statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    } {
        let (key, value) = row;
        let Some(old) = key.strip_prefix("chat_draft_") else {
            continue;
        };
        if let Some(new) = mapping.get(old) {
            drafts.push((format!("chat_draft_{new}"), old.to_owned(), value));
        }
    }
    for (new_key, old, value) in drafts {
        tx.execute(
            "DELETE FROM app_settings WHERE key=?",
            params![format!("chat_draft_{old}")],
        )?;
        tx.execute(
            "INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![new_key, value],
        )?;
    }
    Ok(())
}

fn migrate_legacy_progress(tx: &rusqlite::Connection, report: &mut MigrationReport) -> Result<()> {
    let raw: String = tx
        .query_row(
            "SELECT value FROM app_settings WHERE key='video_progress_v1'",
            [],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or_default();
    if raw.is_empty() {
        return Ok(());
    }
    let Ok(mut state) = serde_json::from_str::<Value>(&raw) else {
        report.unresolved += 1;
        tx.execute(
            "INSERT OR IGNORE INTO video_legacy_unresolved(import_namespace, kind, legacy_key, raw_sha256, candidate, error_code, created_ms) VALUES('phase-b','video_progress','video_progress_v1',?,'','BAD_PROGRESS_JSON',?)",
            params![hex::encode(Sha256::digest(raw.as_bytes())), now_ms()],
        )?;
        return Ok(());
    };
    let Some(items) = state.get_mut("items").and_then(Value::as_object_mut) else {
        return Ok(());
    };
    let mut mapped = serde_json::Map::new();
    for (key, value) in std::mem::take(items) {
        if key.starts_with("vp:v2:") {
            mapped.insert(key, value);
            continue;
        }
        let new_key = if let Some(rest) = key.strip_prefix("v:") {
            if let Some((favorite, part)) = rest.rsplit_once(':') {
                let candidates = match part.parse::<u32>().ok() {
                    Some(0) => vec![
                        PartKey::Single,
                        PartKey::BilibiliPart(1),
                        PartKey::MediaIndex(1),
                    ],
                    Some(number) => vec![PartKey::BilibiliPart(number)],
                    None => Vec::new(),
                };
                let mut mapped = None;
                for candidate in candidates {
                    if let Some(token) = target_token_in(tx, favorite, &candidate)? {
                        mapped = Some(format!(
                            "vp:v2:{}:{}:{}",
                            favorite_uuid(favorite),
                            candidate,
                            token.instance_id
                        ));
                        break;
                    }
                }
                mapped
            } else {
                None
            }
        } else if let Some(path) = key.strip_prefix("f:") {
            let canonical = Path::new(path)
                .canonicalize()
                .unwrap_or_else(|_| Path::new(path).to_path_buf())
                .to_string_lossy()
                .into_owned();
            let count: i64 = tx.query_row(
                "SELECT COUNT(*) FROM video_locations WHERE device_path IN (?,?)",
                params![path, canonical],
                |row| row.get(0),
            )?;
            if count > 1 {
                None
            } else {
                instance_for_path_in(tx, Path::new(path))?.and_then(|instance| {
                    let favorite = favorite_for_instance(tx, &instance).ok().flatten()?;
                    instance_part_binding(tx, &instance)
                        .ok()
                        .flatten()
                        .map(|part| format!("vp:v2:{favorite}:{part}:{instance}"))
                })
            }
        } else {
            None
        };
        if let Some(new_key) = new_key {
            mapped.insert(new_key, value);
        } else {
            mapped.insert(key, value);
            report.unresolved += 1;
        }
    }
    *items = mapped;
    if let Some(parts) = state.get_mut("parts").and_then(Value::as_object_mut) {
        let mut mapped = serde_json::Map::new();
        for (key, value) in std::mem::take(parts) {
            if key.starts_with("parts:v2:") {
                mapped.insert(key, value);
                continue;
            }
            if let Some(base) = key.strip_prefix("s:") {
                if let Ok(Some(favorite)) = favorite_for_series(tx, base) {
                    mapped.insert(format!("parts:v2:{}", favorite), value);
                } else {
                    report.unresolved += 1;
                    mapped.insert(key, value);
                }
            } else {
                mapped.insert(key, value);
            }
        }
        *parts = mapped;
    }
    tx.execute(
        "UPDATE app_settings SET value=? WHERE key='video_progress_v1'",
        params![serde_json::to_string(&state)?],
    )?;
    Ok(())
}

pub(super) fn instance_part_in(
    db: &rusqlite::Connection,
    instance: &str,
) -> Result<Option<PartKey>> {
    db.query_row(
        "SELECT part_key FROM video_instances WHERE instance_id=?",
        params![instance],
        |row| row.get::<_, Option<String>>(0),
    )
    .optional()?
    .flatten()
    .map(|value| PartKey::parse(&value))
    .transpose()
}

fn instance_part_binding(db: &rusqlite::Connection, instance: &str) -> Result<Option<PartKey>> {
    if let Some(part) = instance_part_in(db, instance)? {
        return Ok(Some(part));
    }
    db.query_row(
        "SELECT part_key FROM video_favorite_parts WHERE instance_id=? ORDER BY rowid DESC LIMIT 1",
        params![instance],
        |row| row.get::<_, String>(0),
    )
    .optional()?
    .map(|value| PartKey::parse(&value))
    .transpose()
}

pub(super) fn favorite_for_instance(
    db: &rusqlite::Connection,
    instance: &str,
) -> Result<Option<String>> {
    db.query_row(
        "SELECT favorite_id FROM video_favorite_parts WHERE instance_id=? ORDER BY rowid DESC LIMIT 1",
        params![instance],
        |row| row.get(0),
    )
    .optional()
    .map_err(Into::into)
}

pub(super) fn favorite_for_series(db: &rusqlite::Connection, base: &str) -> Result<Option<String>> {
    let work_id = crate::process::normalize_bilibili(base)
        .unwrap_or_else(|_| base.into())
        .rsplit('/')
        .next()
        .unwrap_or(base)
        .to_owned();
    let ids: Vec<String> = {
        let mut statement = db.prepare(
            "SELECT favorite_id FROM video_favorites WHERE platform='bilibili' AND work_id=? ORDER BY created_ms",
        )?;
        statement
            .query_map(params![work_id], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    // Ambiguous legacy anchors are left unmapped instead of picking one.
    Ok((ids.len() == 1).then(|| ids[0].clone()))
}

pub(super) fn favorite_has_all_parts(
    db: &rusqlite::Connection,
    favorite: &str,
    video: &Video,
) -> Result<bool> {
    let expected: Vec<PartKey> = if let Some(series) = &video.series {
        series
            .parts
            .iter()
            .filter(|part| part.path.is_some())
            .map(|part| PartKey::BilibiliPart(part.number))
            .collect()
    } else {
        vec![part_for(video.origin.as_ref(), None, 0)]
    };
    for part in expected {
        let found: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM video_favorite_parts WHERE favorite_id=? AND part_key=?)",
            params![favorite, part.as_str()],
            |row| row.get(0),
        )?;
        if !found {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn update_locations(
    db: &rusqlite::Connection,
    favorite: &str,
    video: &Video,
) -> Result<()> {
    let mut paths = Vec::new();
    if let Some(series) = &video.series {
        for part in &series.parts {
            if let Some(path) = &part.path {
                paths.push((PartKey::BilibiliPart(part.number), path.clone()));
            }
        }
    } else {
        paths.push((part_for(video.origin.as_ref(), None, 0), video.path.clone()));
    }
    for (part, path) in paths {
        if let Some(instance) = db
            .query_row(
                "SELECT instance_id FROM video_favorite_parts WHERE favorite_id=? AND part_key=? ORDER BY rowid DESC LIMIT 1",
                params![favorite, part.as_str()],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        {
            let canonical = path.canonicalize().unwrap_or(path);
            // A path can only have one device location. If a stale/orphan row
            // occupies the target path, detach it before moving this instance.
            let occupied: Option<String> = db
                .query_row(
                    "SELECT instance_id FROM video_locations WHERE device_path=? AND instance_id<>?",
                    params![canonical.to_string_lossy(), instance],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(other) = occupied {
                let bound: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM video_favorite_parts WHERE instance_id=?)",
                    params![other],
                    |row| row.get(0),
                )?;
                if bound {
                    // Another live favorite owns this path; do not steal it.
                    continue;
                }
                db.execute(
                    "DELETE FROM video_locations WHERE device_path=? AND instance_id=?",
                    params![canonical.to_string_lossy(), other],
                )?;
            }
            let changed = db.execute(
                "UPDATE video_locations SET device_path=?, available=?, verified=0, file_sha256=NULL, length=NULL, updated_ms=? WHERE instance_id=? AND device_path<>?",
                params![canonical.to_string_lossy(), u8::from(canonical.is_file()), now_ms(), instance, canonical.to_string_lossy()],
            )?;
            db.execute(
                "UPDATE video_locations SET available=?, updated_ms=? WHERE instance_id=?",
                params![u8::from(canonical.is_file()), now_ms(), instance],
            )?;
            if changed > 0 {
                db.execute(
                    "UPDATE video_favorite_parts SET binding_revision=? WHERE favorite_id=? AND part_key=? AND instance_id=?",
                    params![format!("bind:{}", uuid::Uuid::new_v4()), favorite, part.as_str(), instance],
                )?;
            }
        }
    }
    Ok(())
}
