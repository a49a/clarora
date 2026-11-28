//! Install the existing revision journal and triggers when opening a library.
use super::schema::{PREFERENCES, SETTINGS, TABLES};
use crate::video_library::{FAVORITES_KEY, GROUPS_KEY};
use anyhow::Result;

pub(super) fn install(db: &rusqlite::Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS cloud_sync_identity(singleton INTEGER PRIMARY KEY CHECK(singleton=1),device_id TEXT NOT NULL,last_ms INTEGER NOT NULL DEFAULT 0,sequence INTEGER NOT NULL DEFAULT 0,applying INTEGER NOT NULL DEFAULT 0,tracking INTEGER NOT NULL DEFAULT 0);
         INSERT OR IGNORE INTO cloud_sync_identity(singleton,device_id) VALUES(1,lower(hex(randomblob(16))));
         CREATE TABLE IF NOT EXISTS cloud_sync_journal(id INTEGER PRIMARY KEY AUTOINCREMENT,table_name TEXT NOT NULL,record_key TEXT NOT NULL,modified_ms INTEGER NOT NULL,sequence INTEGER NOT NULL,deleted INTEGER NOT NULL,payload TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS cloud_sync_revisions(table_name TEXT NOT NULL,record_key TEXT NOT NULL,modified_ms INTEGER NOT NULL,sequence INTEGER NOT NULL,deleted INTEGER NOT NULL,payload TEXT NOT NULL,PRIMARY KEY(table_name,record_key));
         CREATE TABLE IF NOT EXISTS cloud_sync_entities(scope TEXT NOT NULL,entity_key TEXT NOT NULL,value TEXT NOT NULL,local_sequence INTEGER NOT NULL,PRIMARY KEY(scope,entity_key));
         CREATE TABLE IF NOT EXISTS cloud_sync_status(scope TEXT PRIMARY KEY,last_success TEXT NOT NULL,last_error TEXT NOT NULL DEFAULT '');"
    )?;
    // Keep the extra setting tracked even when an older client installed the original triggers.
    for (spec, video_groups) in TABLES
        .iter()
        .chain([&SETTINGS])
        .map(|spec| (spec, false))
        .chain([(&SETTINGS, true)])
    {
        let table = spec.name;
        let columns = spec.columns;
        for (name, operation, row) in [
            ("insert", "INSERT", "NEW"),
            ("update", "UPDATE", "NEW"),
            ("delete", "DELETE", "OLD"),
        ] {
            let predicate = if video_groups {
                format!("AND {row}.key='{GROUPS_KEY}'")
            } else if table == "app_settings" {
                let exact = PREFERENCES
                    .iter()
                    .copied()
                    .chain([FAVORITES_KEY])
                    .map(|key| format!("'{key}'"))
                    .collect::<Vec<_>>()
                    .join(",");
                format!(
                    "AND {row}.key <> 'video_progress_v1' AND ({row}.key IN ({exact}) OR {row}.key LIKE 'reader_progress_%' OR {row}.key LIKE 'key_points_%' OR {row}.key LIKE 'video_subtitles_%' OR {row}.key LIKE 'sub:v2:%')"
                )
            } else {
                String::new()
            };
            let payload = |r: &str| {
                format!(
                    "json_object({})",
                    columns
                        .iter()
                        .map(|c| format!("'{c}',{r}.\"{c}\""))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            };
            let key = |r: &str| {
                format!(
                    "json_array({})",
                    spec.sync_key
                        .iter()
                        .map(|c| format!("{r}.\"{c}\""))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            };
            let statement = |r: &str, deleted: bool, condition: &str| {
                format!(
                "INSERT INTO cloud_sync_journal(table_name,record_key,modified_ms,sequence,deleted,payload) SELECT '{table}',{},last_ms,sequence,{},{} FROM cloud_sync_identity WHERE singleton=1 {condition};
                 INSERT INTO cloud_sync_revisions(table_name,record_key,modified_ms,sequence,deleted,payload) SELECT '{table}',{},last_ms,sequence,{},{} FROM cloud_sync_identity WHERE singleton=1 {condition} ON CONFLICT(table_name,record_key) DO UPDATE SET modified_ms=excluded.modified_ms,sequence=excluded.sequence,deleted=excluded.deleted,payload=excluded.payload;",
                key(r),u8::from(deleted),payload(r),key(r),u8::from(deleted),payload(r))
            };
            let mut body = String::from(
                "UPDATE cloud_sync_identity SET last_ms=MAX(last_ms,CAST(strftime('%s','now') AS INTEGER)*1000+CAST(substr(strftime('%f','now'),4,3) AS INTEGER)),sequence=sequence+1 WHERE singleton=1;",
            );
            if name == "update" {
                body.push_str(&statement(
                    "OLD",
                    true,
                    &format!("AND {} != {}", key("OLD"), key("NEW")),
                ));
            }
            body.push_str(&statement(row, name == "delete", ""));
            let trigger = if video_groups { GROUPS_KEY } else { table };
            // Recreate triggers when a table gains a column so cloud payloads
            // include the new field on existing libraries too.
            db.execute_batch(&format!(
                "DROP TRIGGER IF EXISTS cloud_sync_{trigger}_{name};
                 CREATE TRIGGER cloud_sync_{trigger}_{name} AFTER {operation} ON {table} WHEN (SELECT applying=0 AND tracking=1 FROM cloud_sync_identity WHERE singleton=1) {predicate} BEGIN {body} END;"
            ))?;
        }
    }
    Ok(())
}

/// Track writes to the typed Phase B graph in a local journal. The sync
/// protocol consumes this in Phase D; keeping every mutation journaled now means
/// the migration cannot create untracked rows during the transition.
pub(crate) fn install_video_model(db: &rusqlite::Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS video_model_journal(
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             table_name TEXT NOT NULL,
             record_key TEXT NOT NULL,
             modified_ms INTEGER NOT NULL,
             sequence INTEGER NOT NULL,
             deleted INTEGER NOT NULL,
             payload TEXT NOT NULL
         );",
    )?;
    for (table, key_old, key_new, payload_old, payload_new) in [
        (
            "video_favorites",
            "json_array(OLD.favorite_id)",
            "json_array(NEW.favorite_id)",
            "json_object('favorite_id',OLD.favorite_id,'legacy_id',OLD.legacy_id,'title',OLD.title,'platform',OLD.platform,'work_id',OLD.work_id)",
            "json_object('favorite_id',NEW.favorite_id,'legacy_id',NEW.legacy_id,'title',NEW.title,'platform',NEW.platform,'work_id',NEW.work_id)",
        ),
        (
            "video_favorite_parts",
            "json_array(OLD.favorite_id,OLD.part_key,OLD.instance_id)",
            "json_array(NEW.favorite_id,NEW.part_key,NEW.instance_id)",
            "json_object('favorite_id',OLD.favorite_id,'part_key',OLD.part_key,'instance_id',OLD.instance_id,'binding_revision',OLD.binding_revision)",
            "json_object('favorite_id',NEW.favorite_id,'part_key',NEW.part_key,'instance_id',NEW.instance_id,'binding_revision',NEW.binding_revision)",
        ),
        (
            "video_instances",
            "json_array(OLD.instance_id)",
            "json_array(NEW.instance_id)",
            "json_object('instance_id',OLD.instance_id,'expected_sha256',OLD.expected_sha256,'expected_length',OLD.expected_length,'retention',OLD.retention)",
            "json_object('instance_id',NEW.instance_id,'expected_sha256',NEW.expected_sha256,'expected_length',NEW.expected_length,'retention',NEW.retention)",
        ),
        (
            "video_locations",
            "json_array(OLD.location_id)",
            "json_array(NEW.location_id)",
            "json_object('location_id',OLD.location_id,'instance_id',OLD.instance_id,'device_path',OLD.device_path,'available',OLD.available,'verified',OLD.verified)",
            "json_object('location_id',NEW.location_id,'instance_id',NEW.instance_id,'device_path',NEW.device_path,'available',NEW.available,'verified',NEW.verified)",
        ),
        (
            "video_favorite_groups",
            "json_array(OLD.favorite_id)",
            "json_array(NEW.favorite_id)",
            "json_object('favorite_id',OLD.favorite_id,'group_name',OLD.group_name)",
            "json_object('favorite_id',NEW.favorite_id,'group_name',NEW.group_name)",
        ),
    ] {
        for (event, key, payload, deleted) in [
            ("insert", key_new, payload_new, 0),
            ("update", key_new, payload_new, 0),
            ("delete", key_old, payload_old, 1),
        ] {
            db.execute_batch(&format!(
                "DROP TRIGGER IF EXISTS video_model_{table}_{event};
                 CREATE TRIGGER video_model_{table}_{event} AFTER {event_upper} ON {table} WHEN (SELECT applying=0 FROM cloud_sync_identity WHERE singleton=1) BEGIN
                   UPDATE cloud_sync_identity SET last_ms=MAX(last_ms,CAST(strftime('%s','now') AS INTEGER)*1000+CAST(substr(strftime('%f','now'),4,3) AS INTEGER)),sequence=sequence+1 WHERE singleton=1;
                   INSERT INTO video_model_journal(table_name,record_key,modified_ms,sequence,deleted,payload)
                   SELECT '{table}',{key},last_ms,sequence,{deleted},{payload} FROM cloud_sync_identity WHERE singleton=1;
                 END;",
                event_upper = if event == "delete" { "DELETE" } else if event == "update" { "UPDATE" } else { "INSERT" }
            ))?;
        }
    }
    Ok(())
}
