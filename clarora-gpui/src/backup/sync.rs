//! Device revision tracking and last-modified-wins cloud synchronization.
use super::cloud::{self, Attachment, Prepared, Session, Snapshot};
use super::*;
use crate::data::schema::TableSpec;
use crate::object_storage::UploadReporter;
use crate::video_library::{Collection, FAVORITES_KEY, GROUPS_KEY};
use std::collections::BTreeSet;
mod apply;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
struct Version {
    modified_ms: i64,
    device: String,
    sequence: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Entry {
    kind: String,
    identity: Value,
    version: Version,
    value: Option<Value>,
}
#[derive(Clone, Serialize, Deserialize, Default)]
struct Envelope {
    format_version: u32,
    records: BTreeMap<String, Entry>,
    files: BTreeMap<String, Attachment>,
    sources: BTreeMap<String, String>,
    /// Favorite UUID aliases produced by duplicate-source merging (loser→keeper).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    aliases: BTreeMap<String, String>,
}
struct Local {
    envelope: Envelope,
    paths: BTreeMap<String, PathBuf>,
    source_paths: BTreeMap<String, PathBuf>,
    fingerprint: String,
    sequence: u64,
    prepared: Prepared,
}
fn entity_key(kind: &str, identity: &Value) -> String {
    json!([kind, identity]).to_string()
}
fn blob(file: &Attachment) -> String {
    format!("blob:{}.{}", file.sha256, file.extension)
}
fn fingerprint(lib: &Library) -> Result<String> {
    let (data, mut settings) = lib.vault_with_settings()?;
    // Local playback progress is not part of the sync payload; saving a
    // position must not invalidate an in-flight sync capture.
    settings.remove("video_progress_v1");
    Ok(hash(&serde_json::to_string(&(data, settings))?))
}
fn clock(db: &rusqlite::Connection) -> Result<(String, i64, u64)> {
    Ok(db.query_row(
        "SELECT device_id,last_ms,sequence FROM cloud_sync_identity WHERE singleton=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?)
}
fn mint(db: &rusqlite::Connection) -> Result<Version> {
    db.execute("UPDATE cloud_sync_identity SET last_ms=MAX(last_ms,CAST(strftime('%s','now') AS INTEGER)*1000+CAST(substr(strftime('%f','now'),4,3) AS INTEGER)),sequence=sequence+1 WHERE singleton=1",[])?;
    let (device, modified_ms, sequence) = clock(db)?;
    Ok(Version {
        modified_ms,
        device,
        sequence,
    })
}
fn word_reference(id: &str, words: &BTreeMap<String, String>) -> String {
    words
        .get(id)
        .map(|word| format!("word/{word}"))
        .unwrap_or_else(|| id.into())
}
fn stable_identity(spec: &TableSpec, row: &Row, words: &BTreeMap<String, String>) -> Value {
    let table = spec.name;
    let mut row = row.clone();
    if table == "review_schedule" && text(&row, "card_kind") == "word" {
        row.insert(
            "card_id".into(),
            json!(word_reference(&text(&row, "card_id"), words)),
        );
    }
    if table == "discover_favorites"
        && let Some(id) = text(&row, "key").strip_prefix("word:")
    {
        let value = format!("word:{}", word_reference(id, words));
        row.insert("key".into(), json!(value));
    }
    spec.identity(&row)
}
fn canonical_context(binding: &ContextBinding) -> String {
    hash(&json!(["cloud-material", binding.page, binding.path, binding.cue]).to_string())
}
fn fix_chat_contexts(
    data: &mut BTreeMap<String, Vec<Row>>,
    mapping: &HashMap<String, String>,
) -> Result<()> {
    for row in data
        .get_mut("ai_records")
        .into_iter()
        .flatten()
        .filter(|r| text(r, "kind") == "chat")
    {
        let mut payload: Value = serde_json::from_str(&text(row, "payload"))?;
        if let Some(context) = payload["context"].as_str().and_then(|s| mapping.get(s)) {
            payload["context"] = json!(context);
            row.insert("payload".into(), json!(payload.to_string()));
        }
    }
    Ok(())
}
fn capture(lib: &Library, scope: &str, cancel: &Cancel) -> Result<Local> {
    let before = fingerprint(lib)?;
    let prepared = cloud::prepare_for_sync(lib, cancel)?;
    ensure!(
        fingerprint(lib)? == before,
        "SYNC_LOCAL_CHANGED: 本机资料正在更新，正在重新整理"
    );
    let mut manifest = prepared.snapshot.manifest.clone();
    let originals = manifest.data.clone();
    let mut word_ids = originals["words"]
        .iter()
        .map(|r| (text(r, "id"), text(r, "word")))
        .collect::<BTreeMap<_, _>>();
    let mut files = BTreeMap::new();
    let mut paths = BTreeMap::new();
    let mut refs = HashMap::new();
    // A favorite's own media reference must be stable across devices so two
    // independent favorites never collapse into one local path after a merge.
    let mut reference_owner: HashMap<String, String> = HashMap::new();
    if let Some(videos) = manifest
        .library
        .as_ref()
        .and_then(|library| library.videos.as_ref())
    {
        for video in &videos.items {
            reference_owner.insert(video.path.to_string_lossy().into_owned(), video.id.clone());
            if let Some(series) = &video.series {
                for (index, part) in series.parts.iter().enumerate() {
                    if let Some(path) = &part.path {
                        reference_owner.insert(
                            path.to_string_lossy().into_owned(),
                            format!("{}:{}", video.id, index),
                        );
                    }
                }
            }
        }
    }
    for (reference, file) in &prepared.snapshot.attachments {
        let base = blob(file);
        // Two favorites can legitimately share bytes. Give each media
        // reference its own stable alias so they keep independent local paths
        // while the cloud still stores a single object/chunk set.
        let stable = if let Some(owner) = reference_owner.get(reference) {
            format!("{base}#{owner}")
        } else if files.contains_key(&base) {
            format!("{}#{}", base, &hash(reference)[..16])
        } else {
            base
        };
        refs.insert(reference.clone(), stable.clone());
        files.insert(stable.clone(), file.clone());
        paths.insert(stable, prepared.paths[reference].clone());
    }
    map_manifest(&mut manifest, |reference| {
        Ok(refs
            .get(reference)
            .cloned()
            .unwrap_or_else(|| reference.into()))
    })?;
    let mut source_paths_local = BTreeMap::new();
    let mut capture_aliases = BTreeMap::new();
    if let Some(mut videos) = Collection::from_settings(&Collection::saved_settings(&lib.db()?)?)? {
        let (ids, _) = videos.merge_duplicate_sources_in_memory();
        capture_aliases = ids;
        for (path, url) in source_paths(&LibraryState {
            videos: Some(videos.clone()),
            ..Default::default()
        })? {
            let key = format!("source:{}", hash(&url));
            let trusted = !path.is_file()
                || (path.is_file()
                    && std::fs::metadata(&path).is_ok_and(|metadata| metadata.len() > 0)
                    && crate::video_source::Origin::parse_url(&url).is_ok_and(|origin| {
                        crate::video_source::media_matches_origin(&path, &origin)
                    }));
            let playable =
                path.is_file() && std::fs::metadata(&path).is_ok_and(|metadata| metadata.len() > 0);
            if trusted && (playable || !source_paths_local.contains_key(&key)) {
                source_paths_local.insert(key, path);
            }
        }
        // External origins live on the collection, not on the bilibili series
        // helper, and use Origin::source_key() (platform/id/media index). Never
        // index bilibili series by video.origin: the current favorite may keep
        // another part's file while its origin points at a different part.
        for video in &videos.items {
            if let Some(origin) = &video.origin
                && origin.platform != crate::video_source::Platform::Bilibili
            {
                let key = format!("source:{}", origin.source_key());
                if video.path.is_file()
                    && !crate::video_source::media_matches_origin(&video.path, origin)
                {
                    continue;
                }
                if video.path.is_file() || !source_paths_local.contains_key(&key) {
                    source_paths_local.insert(key, video.path.clone());
                }
            }
        }
    }
    let mut library = manifest.library.take().unwrap_or_default();
    if let Some(collection) = &mut library.videos {
        for video in &mut collection.items {
            // A user-protected favorite keeps its attachment references; the
            // remote device must receive the original, not just the link.
            if video.keep_local {
                continue;
            }
            if let Some(series) = &mut video.series {
                let current = series
                    .current
                    .unwrap_or(series.requested)
                    .min(series.parts.len().saturating_sub(1));
                for index in 0..series.parts.len() {
                    let url = series.url(index)?;
                    let reference = format!("source:{}", hash(&url));
                    manifest.sources.insert(reference.clone(), url);
                    series.parts[index].path = Some(PathBuf::from(&reference));
                    if index == current {
                        video.path = PathBuf::from(reference);
                    }
                }
            }
        }
    }
    let mut contexts = HashMap::new();
    for binding in &mut library.contexts {
        let context = canonical_context(binding);
        contexts.insert(binding.context.clone(), context.clone());
        binding.context = context;
    }
    fix_chat_contexts(&mut manifest.data, &contexts)?;
    let db = lib.db()?;
    let mut revisions = HashMap::new();
    let mut statement=db.prepare("SELECT table_name,record_key,modified_ms,sequence,deleted,payload FROM cloud_sync_revisions")?;
    for row in statement.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, u64>(3)?,
            r.get::<_, bool>(4)?,
            r.get::<_, String>(5)?,
        ))
    })? {
        let (t, k, ms, seq, deleted, payload) = row?;
        revisions.insert((t, k), (ms, seq, deleted, payload));
    }
    drop(statement);
    let mut observed = BTreeMap::new();
    let mut statement = db
        .prepare("SELECT entity_key,value,local_sequence FROM cloud_sync_entities WHERE scope=?")?;
    for row in statement.query_map([scope], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, u64>(2)?,
        ))
    })? {
        let (key, value, seq) = row?;
        let entry = serde_json::from_str::<Entry>(&value)?;
        // Historical local progress entities must not produce tombstones or
        // keep retrying a payload that is no longer part of sync.
        if is_historical_progress_entity(&entry) {
            continue;
        }
        observed.insert(key, (entry, seq));
    }
    drop(statement);
    for deleted in [true, false] {
        for ((table, _), (_, _, is_deleted, payload)) in &revisions {
            if table == "words"
                && *is_deleted == deleted
                && let Ok(row) = serde_json::from_str::<Row>(payload)
            {
                word_ids.insert(text(&row, "id"), text(&row, "word"));
            }
        }
    }
    for row in &originals["words"] {
        word_ids.insert(text(row, "id"), text(row, "word"));
    }
    let (device, _, _) = clock(&db)?;
    let mut values = BTreeMap::<String, (String, Value, Value, Option<(String, String)>)>::new();
    let mut add = |kind: &str, identity: Value, value: Value, raw: Option<(String, String)>| {
        values.insert(
            entity_key(kind, &identity),
            (kind.into(), identity, value, raw),
        );
    };
    for spec in TABLES {
        let table = spec.name;
        for (index, row) in manifest
            .data
            .get_mut(table)
            .context("同步缺少资料表")?
            .iter_mut()
            .enumerate()
        {
            let original = &originals[table][index];
            let raw = Some((table.to_string(), spec.identity(original).to_string()));
            if table == "words" {
                row.remove("id");
            }
            if table == "review_schedule" && text(row, "card_kind") == "word" {
                row.insert(
                    "card_id".into(),
                    json!(word_reference(&text(row, "card_id"), &word_ids)),
                );
            }
            if table == "discover_favorites" {
                let key = text(row, "key");
                if let Some(id) = key.strip_prefix("word:") {
                    let stable = word_reference(id, &word_ids);
                    row.insert("key".into(), json!(format!("word:{stable}")));
                    if let Ok(mut payload) = serde_json::from_str::<Value>(&text(row, "payload")) {
                        if payload["id"].is_string() || payload["id"].is_number() {
                            payload["id"] = json!(stable);
                        }
                        row.insert("payload".into(), json!(payload.to_string()));
                    }
                }
            }
            let identity = spec.identity(row);
            add(table, identity, Value::Object(row.clone()), raw);
        }
    }
    if let Some(collection) = library.videos {
        for group in collection.groups {
            add(
                "video_group",
                json!(group.to_lowercase()),
                json!(group),
                Some(("app_settings".into(), json!([GROUPS_KEY]).to_string())),
            );
        }
        for video in collection.items {
            add(
                "video",
                json!(video.id),
                serde_json::to_value(video)?,
                Some(("app_settings".into(), json!([FAVORITES_KEY]).to_string())),
            );
        }
    }
    for mut book in library.books {
        let ext = Path::new(&book.name)
            .extension()
            .and_then(|s| s.to_str())
            .context("书籍扩展名")?;
        book.name = format!(
            "{}.{}",
            crate::ebook::display_name(Path::new(&book.name)),
            ext
        );
        add("book", json!(book.path), serde_json::to_value(book)?, None);
    }
    for subtitle in library.subtitles {
        let raw = paths
            .get(&subtitle.video)
            .or_else(|| source_paths_local.get(&subtitle.video))
            .and_then(|path| crate::video_subtitles::identity_key_for(lib, path).ok())
            .map(|key| ("app_settings".into(), json!([key]).to_string()));
        add(
            "subtitle",
            json!(subtitle.video),
            serde_json::to_value(subtitle)?,
            raw,
        );
    }
    for binding in library.contexts {
        add(
            "context",
            json!(binding.context),
            serde_json::to_value(binding)?,
            None,
        );
    }
    for (key, value) in library.settings {
        if key.starts_with("chat_draft_")
            || [
                "last_page",
                "navigation_open",
                "library_group",
                "last_listening_audio",
            ]
            .contains(&key.as_str())
        {
            continue;
        }
        add(
            "setting",
            json!(key),
            json!(value),
            Some(("app_settings".into(), json!([key]).to_string())),
        );
    }
    let mut records = BTreeMap::new();
    let group_revision = revisions.get(&("app_settings".into(), json!([GROUPS_KEY]).to_string()));
    for (key, (kind, identity, value, raw)) in values {
        let old = observed.get(&key);
        let changed = old.is_none_or(|(e, _)| e.value.as_ref() != Some(&value));
        let revision = raw.as_ref().and_then(|r| revisions.get(r));
        let revision = if kind == "video"
            && old.is_some_and(|(entry, _)| {
                entry
                    .value
                    .as_ref()
                    .and_then(|video| video["group"].as_str())
                    != value["group"].as_str()
            }) {
            revision
                .into_iter()
                .chain(group_revision)
                .max_by_key(|r| r.1)
        } else {
            revision
        };
        let individual = kind == "setting" || kind == "subtitle" || table_spec(&kind).is_some();
        let edited = individual
            && old.is_some_and(|(_, seen)| revision.is_some_and(|(_, seq, _, _)| seq > seen));
        let version = if !changed && !edited {
            old.unwrap().0.version.clone()
        } else if let Some((ms, seq, _, _)) =
            revision.filter(|(_, seq, _, _)| old.is_none_or(|(_, seen)| seq > seen))
        {
            Version {
                modified_ms: *ms,
                device: device.clone(),
                sequence: *seq,
            }
        } else if old.is_some() {
            mint(&db)?
        } else {
            Version {
                modified_ms: 0,
                device: device.clone(),
                sequence: 0,
            }
        };
        records.insert(
            key,
            Entry {
                kind,
                identity,
                version,
                value: Some(value),
            },
        );
    }
    for (key, (old, seen)) in &observed {
        if records.contains_key(key) {
            continue;
        }
        if old.value.is_none() {
            records.insert(key.clone(), old.clone());
            continue;
        }
        let deletion = revisions
            .iter()
            .filter(|((table, _), (_, seq, deleted, _))| {
                table == &old.kind && *deleted && seq > seen
            })
            .find_map(|((table, _), (ms, seq, _, payload))| {
                let row = serde_json::from_str::<Row>(payload).ok()?;
                (entity_key(table, &stable_identity(table_spec(table)?, &row, &word_ids)) == *key)
                    .then_some(Version {
                        modified_ms: *ms,
                        device: device.clone(),
                        sequence: *seq,
                    })
            })
            .or_else(|| {
                let raw = match old.kind.as_str() {
                    "video" => Some(json!([FAVORITES_KEY]).to_string()),
                    "video_group" => Some(json!([GROUPS_KEY]).to_string()),
                    "setting" => Some(json!([old.identity.as_str()?]).to_string()),
                    "subtitle" => {
                        let uri = old.identity.as_str()?;
                        let path = paths.get(uri).or_else(|| source_paths_local.get(uri))?;
                        Some(
                            json!([crate::video_subtitles::identity_key_for(lib, path).ok()?])
                                .to_string(),
                        )
                    }
                    _ => None,
                }?;
                let (ms, seq, _, _) = revisions.get(&("app_settings".into(), raw))?;
                (*seq > *seen).then_some(Version {
                    modified_ms: *ms,
                    device: device.clone(),
                    sequence: *seq,
                })
            });
        records.insert(
            key.clone(),
            Entry {
                value: None,
                version: match deletion {
                    Some(version) => version,
                    None => mint(&db)?,
                },
                ..old.clone()
            },
        );
    }
    let (_, _, sequence) = clock(&db)?;
    let tx = rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)?;
    ensure!(
        fingerprint(lib)? == before && clock(&tx)?.2 == sequence,
        "SYNC_LOCAL_CHANGED: 本机资料在整理期间发生变化，正在重新整理"
    );
    for (key, entry) in &records {
        check_cancel(cancel)?;
        tx.execute("INSERT INTO cloud_sync_entities(scope,entity_key,value,local_sequence) VALUES(?,?,?,?) ON CONFLICT(scope,entity_key) DO UPDATE SET value=excluded.value,local_sequence=excluded.local_sequence",rusqlite::params![scope,key,serde_json::to_string(entry)?,sequence])?;
    }
    tx.commit()?;
    Ok(Local {
        envelope: Envelope {
            format_version: 3,
            records,
            files,
            sources: manifest.sources,
            aliases: capture_aliases,
        },
        paths,
        source_paths: source_paths_local,
        fingerprint: before,
        sequence,
        prepared,
    })
}

fn is_historical_progress_entity(entry: &Entry) -> bool {
    entry.kind == "setting" && entry.identity.as_str() == Some("video_progress_v1")
}

fn merge(mut local: Envelope, remote: Envelope) -> Result<Envelope> {
    ensure!(remote.format_version == 3, "同步格式不支持");
    local
        .records
        .retain(|_, entry| !is_historical_progress_entity(entry));
    let mut path_transitions: Vec<(String, String)> = Vec::new();
    for (key, mut entry) in remote.records {
        if is_historical_progress_entity(&entry) {
            continue;
        }
        ensure!(
            key == entity_key(&entry.kind, &entry.identity)
                && (table_spec(&entry.kind).is_some()
                    || [
                        "video",
                        "video_group",
                        "book",
                        "subtitle",
                        "context",
                        "setting"
                    ]
                    .contains(&entry.kind.as_str()))
                && entry.version.modified_ms >= 0
                && entry.version.modified_ms < i64::MAX - 1
                && !entry.version.device.is_empty()
                && entry.version.device.len() <= 128
                && entry
                    .version
                    .device
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-'),
            "同步实体标识不一致"
        );
        let replace = local.records.get(&key).is_none_or(|old| {
            entry.version > old.version
                || (entry.version == old.version
                    && hash(&serde_json::to_string(&entry.value).unwrap_or_default())
                        > hash(&serde_json::to_string(&old.value).unwrap_or_default()))
        });
        let mut merged_old_entry = None;
        if entry.kind == "video"
            && let (Some(old_value), Some(new_value)) = (
                local
                    .records
                    .get(&key)
                    .and_then(|record| record.value.as_ref()),
                entry.value.as_ref(),
            )
        {
            // Reconcile both directions: the loser path's dependent learning
            // data must follow the winning path regardless of which side wins.
            if replace {
                collect_video_path_transitions(old_value, new_value, &mut path_transitions);
                if let (Ok(mut winner), Ok(loser)) = (
                    serde_json::from_value::<crate::video_library::Video>(new_value.clone()),
                    serde_json::from_value::<crate::video_library::Video>(old_value.clone()),
                ) && merge_series_parts(&mut winner, &loser, &mut path_transitions)
                {
                    entry.value = Some(json!(winner));
                    entry.version = bump_repair_version(&entry.version);
                }
            } else {
                collect_video_path_transitions(new_value, old_value, &mut path_transitions);
                if let (Ok(mut winner), Ok(loser)) = (
                    serde_json::from_value::<crate::video_library::Video>(old_value.clone()),
                    serde_json::from_value::<crate::video_library::Video>(new_value.clone()),
                ) && let Some(mut old_entry) = local.records.get(&key).cloned()
                    && merge_series_parts(&mut winner, &loser, &mut path_transitions)
                {
                    old_entry.value = Some(json!(winner));
                    old_entry.version = bump_repair_version(&old_entry.version);
                    merged_old_entry = Some(old_entry);
                }
            }
        }
        if replace {
            local.records.insert(key, entry);
        } else if let Some(old_entry) = merged_old_entry {
            local.records.insert(key, old_entry);
        }
    }
    for (key, file) in remote.files {
        local.files.insert(key, file);
    }
    local.sources.extend(remote.sources);
    local.aliases.extend(remote.aliases);
    // Normalize duplicate entities before dependency repair so its tombstones
    // cannot race ahead of the loser/keeper path transitions.
    normalize_video_duplicates(&mut local)?;
    reconcile_video_paths(&mut local.records, &path_transitions)?;
    repair_dependencies(&mut local)?;
    Ok(local)
}

/// Two video entities that project to the same media reference (source/ blob)
/// must be merged before a snapshot is validated; otherwise the manifest check
/// rejects the whole sync head for a duplicate path.
fn conflicting_series_ref(
    keeper: &crate::video_library::Video,
    loser: &crate::video_library::Video,
    reserved: &BTreeSet<String>,
) -> Option<(PathBuf, usize)> {
    let keeper_series = keeper.series.as_ref()?;
    let loser_series = loser.series.as_ref()?;
    let conflict = keeper_series.parts.iter().any(|keeper_part| {
        loser_series
            .parts
            .iter()
            .find(|loser_part| loser_part.number == keeper_part.number)
            .is_some_and(|loser_part| match (&keeper_part.path, &loser_part.path) {
                (Some(keeper), Some(loser)) => keeper != loser,
                _ => false,
            })
    });
    if !conflict {
        return None;
    }
    loser_series
        .parts
        .iter()
        .enumerate()
        .find_map(|(index, part)| {
            let path = part.path.as_ref()?;
            let used = keeper.path == *path
                || keeper_series
                    .parts
                    .iter()
                    .any(|keeper_part| keeper_part.path.as_ref() == Some(path))
                || reserved.contains(&path.to_string_lossy().into_owned());
            (!used).then(|| (path.clone(), index))
        })
}

fn normalize_video_duplicates(envelope: &mut Envelope) -> Result<()> {
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (key, entry) in &envelope.records {
        if entry.kind != "video" {
            continue;
        }
        let Some(value) = entry.value.as_ref() else {
            continue;
        };
        let Ok(video) = serde_json::from_value::<crate::video_library::Video>(value.clone()) else {
            continue;
        };
        let source_identity = video
            .origin
            .as_ref()
            .map(|origin| format!("origin:{}", origin.source_key()))
            .or_else(|| {
                video
                    .series
                    .as_ref()
                    .map(|series| format!("series:{}", series.base))
            })
            .unwrap_or_default();
        groups
            .entry(format!(
                "{}|{source_identity}",
                video.path.to_string_lossy()
            ))
            .or_default()
            .push(key.clone());
    }
    let mut transitions = Vec::new();
    for members in groups.values() {
        if members.len() < 2 {
            continue;
        }
        let keeper_key = members
            .iter()
            .max_by(|left_key, right_key| {
                envelope
                    .records
                    .get(*left_key)
                    .map(|entry| &entry.version)
                    .cmp(&envelope.records.get(*right_key).map(|entry| &entry.version))
                    .then_with(|| left_key.cmp(right_key))
            })
            .unwrap()
            .clone();
        let Some(mut keeper_entry) = envelope.records.get(&keeper_key).cloned() else {
            continue;
        };
        let Some(keeper_value) = keeper_entry.value.clone() else {
            continue;
        };
        let Ok(mut keeper_video) =
            serde_json::from_value::<crate::video_library::Video>(keeper_value)
        else {
            continue;
        };
        let keeper_path = keeper_video.path.to_string_lossy().into_owned();
        let mut reserved_paths: BTreeSet<String> = BTreeSet::new();
        reserved_paths.insert(keeper_path.clone());
        if let Some(series) = &keeper_video.series {
            for part in &series.parts {
                if let Some(path) = &part.path {
                    reserved_paths.insert(path.to_string_lossy().into_owned());
                }
            }
        }
        for loser_key in members.iter().filter(|key| **key != keeper_key) {
            let Some(loser_entry) = envelope.records.get(loser_key).cloned() else {
                continue;
            };
            let Some(loser_value) = loser_entry.value.clone() else {
                continue;
            };
            let Ok(mut loser_video) =
                serde_json::from_value::<crate::video_library::Video>(loser_value)
            else {
                continue;
            };
            if let Some((path, index)) =
                conflicting_series_ref(&keeper_video, &loser_video, &reserved_paths)
            {
                // Keeping both favorites is safer than dropping one part; give
                // the loser a unique top path from its own part list.
                reserved_paths.insert(path.to_string_lossy().into_owned());
                loser_video.path = path;
                if let Some(series) = &mut loser_video.series {
                    series.current = Some(index);
                }
                let mut adjusted = loser_entry;
                adjusted.value = Some(json!(loser_video));
                adjusted.version = bump_repair_version(&adjusted.version);
                envelope.records.insert(loser_key.clone(), adjusted);
                continue;
            }
            envelope.records.remove(loser_key);
            let loser_video = loser_video;
            let loser_path = loser_video.path.to_string_lossy().into_owned();
            if loser_path != keeper_path {
                transitions.push((loser_path, keeper_path.clone()));
            }
            if loser_video.id != keeper_video.id {
                envelope
                    .aliases
                    .insert(loser_video.id.clone(), keeper_video.id.clone());
            }
            keeper_video.keep_local |= loser_video.keep_local;
            if keeper_video.group.is_empty() && !loser_video.group.is_empty() {
                keeper_video.group = loser_video.group.clone();
            }
            if let (Some(keeper_origin), Some(loser_origin)) =
                (&mut keeper_video.origin, &loser_video.origin)
                && keeper_origin.source_key() == loser_origin.source_key()
                && loser_origin.requires_credentials
            {
                keeper_origin.requires_credentials = true;
            }
            if let (Some(keeper_series), Some(loser_series)) =
                (&mut keeper_video.series, &loser_video.series)
            {
                for loser_part in &loser_series.parts {
                    if let Some(keeper_part) = keeper_series
                        .parts
                        .iter_mut()
                        .find(|part| part.number == loser_part.number)
                    {
                        if keeper_part.path.is_none() && loser_part.path.is_some() {
                            keeper_part.path = loser_part.path.clone();
                        } else if let (Some(old), Some(new)) =
                            (loser_part.path.as_ref(), keeper_part.path.as_ref())
                            && old != new
                        {
                            transitions.push((
                                old.to_string_lossy().into_owned(),
                                new.to_string_lossy().into_owned(),
                            ));
                        }
                    } else {
                        // Preserve a part only the losing duplicate had; its
                        // attachment must stay referenced by the merged entity.
                        keeper_series.parts.push(loser_part.clone());
                    }
                }
                keeper_series.parts.sort_by_key(|part| part.number);
            }
            let tombstone_version = bump_repair_version(&keeper_entry.version);
            envelope.records.insert(
                loser_key.clone(),
                Entry {
                    kind: "video".into(),
                    identity: loser_entry.identity,
                    version: tombstone_version,
                    value: None,
                },
            );
        }
        keeper_entry.value = Some(json!(keeper_video));
        keeper_entry.version = bump_repair_version(&keeper_entry.version);
        envelope.records.insert(keeper_key, keeper_entry);
    }
    reconcile_video_paths(&mut envelope.records, &transitions)?;
    Ok(())
}
fn merge_series_parts(
    winner: &mut crate::video_library::Video,
    loser: &crate::video_library::Video,
    transitions: &mut Vec<(String, String)>,
) -> bool {
    let (Some(winner_series), Some(loser_series)) = (winner.series.as_mut(), loser.series.as_ref())
    else {
        return false;
    };
    let mut changed = false;
    for loser_part in &loser_series.parts {
        if let Some(winner_part) = winner_series
            .parts
            .iter_mut()
            .find(|part| part.number == loser_part.number)
        {
            if winner_part.path.is_none() && loser_part.path.is_some() {
                winner_part.path = loser_part.path.clone();
                changed = true;
            } else if let (Some(old), Some(new)) =
                (loser_part.path.as_ref(), winner_part.path.as_ref())
                && old != new
            {
                transitions.push((
                    old.to_string_lossy().into_owned(),
                    new.to_string_lossy().into_owned(),
                ));
            }
        } else {
            winner_series.parts.push(loser_part.clone());
            changed = true;
        }
    }
    winner_series.parts.sort_by_key(|part| part.number);
    changed
}

fn collect_video_path_transitions(old: &Value, new: &Value, out: &mut Vec<(String, String)>) {
    let Ok(old_video) = serde_json::from_value::<crate::video_library::Video>(old.clone()) else {
        return;
    };
    let Ok(new_video) = serde_json::from_value::<crate::video_library::Video>(new.clone()) else {
        return;
    };
    let old_path = old_video.path.to_string_lossy().into_owned();
    let new_path = new_video.path.to_string_lossy().into_owned();
    if old_path != new_path {
        out.push((old_path, new_path));
    }
    match (old_video.series, new_video.series) {
        (Some(old_series), Some(new_series)) => {
            for old_part in &old_series.parts {
                let Some(new_part) = new_series
                    .parts
                    .iter()
                    .find(|part| part.number == old_part.number)
                else {
                    continue;
                };
                if let (Some(old_path), Some(new_path)) =
                    (old_part.path.as_ref(), new_part.path.as_ref())
                    && old_path != new_path
                {
                    out.push((
                        old_path.to_string_lossy().into_owned(),
                        new_path.to_string_lossy().into_owned(),
                    ));
                }
            }
        }
        (_, None) => {}
        _ => {}
    }
}

fn bump_repair_version(version: &Version) -> Version {
    Version {
        modified_ms: if version.modified_ms < i64::MAX - 2 {
            version.modified_ms + 1
        } else {
            version.modified_ms
        },
        device: "path-repair".into(),
        sequence: 0,
    }
}

fn remap_row_refs(kind: &str, value: &mut Value, mapping: &BTreeMap<&str, &str>) -> bool {
    let Some(row) = value.as_object_mut() else {
        return false;
    };
    let mut changed = false;
    if let Some(spec) = table_spec(kind) {
        for field in spec.media {
            if let Some(Value::String(text)) = row.get_mut(*field)
                && let Some(new) = mapping.get(text.as_str())
            {
                *text = (*new).into();
                changed = true;
            }
        }
    }
    match kind {
        "ai_records" => {
            if row.get("kind").and_then(Value::as_str) == Some("clip_origin")
                && let Some(Value::String(raw)) = row.get_mut("payload")
                && let Ok(mut origin) = serde_json::from_str::<Value>(raw)
                && origin["source"]["page"].as_str() == Some("video")
                && let Some(key) = origin["source"]["key"].as_str()
                && let Some(new) = mapping.get(key)
            {
                origin["source"]["key"] = json!(*new);
                *raw = origin.to_string();
                changed = true;
            }
            if row.get("kind").and_then(Value::as_str) == Some("speaking_question")
                && let Some(Value::String(raw)) = row.get_mut("payload")
                && let Ok(mut payload) = serde_json::from_str::<Value>(raw)
                && let Some(path) = payload["audio"]["path"].as_str()
                && let Some(new) = mapping.get(path)
            {
                payload["audio"]["path"] = json!(*new);
                *raw = payload.to_string();
                changed = true;
            }
        }
        "discover_favorites" => {
            if let Some(Value::String(raw)) = row.get_mut("payload")
                && let Ok(mut payload) = serde_json::from_str::<Value>(raw)
                && let Some(uri) = payload["audio"]["uri"].as_str()
                && let Some(new) = mapping.get(uri)
            {
                payload["audio"]["uri"] = json!(*new);
                *raw = payload.to_string();
                changed = true;
            }
        }
        _ => {}
    }
    changed
}

fn reconcile_video_paths(
    records: &mut BTreeMap<String, Entry>,
    transitions: &[(String, String)],
) -> Result<()> {
    if transitions.is_empty() {
        return Ok(());
    }
    let mut final_paths = BTreeSet::new();
    for entry in records.values().filter(|entry| entry.kind == "video") {
        let Some(value) = entry.value.as_ref() else {
            continue;
        };
        let Ok(video) = serde_json::from_value::<crate::video_library::Video>(value.clone()) else {
            continue;
        };
        final_paths.insert(video.path.to_string_lossy().into_owned());
        if let Some(series) = video.series {
            for part in series.parts {
                if let Some(path) = part.path {
                    final_paths.insert(path.to_string_lossy().into_owned());
                }
            }
        }
    }
    let mapping: BTreeMap<&str, &str> = transitions
        .iter()
        .filter(|(old, new)| old != new && !final_paths.contains(old))
        .map(|(old, new)| (old.as_str(), new.as_str()))
        .collect();
    if mapping.is_empty() {
        return Ok(());
    }
    let mut subtitle_moves: Vec<(String, String)> = Vec::new();
    let mut context_moves: Vec<(String, String, String, String)> = Vec::new();
    let keys: Vec<String> = records.keys().cloned().collect();
    for key in keys {
        let Some(entry) = records.get_mut(&key) else {
            continue;
        };
        if entry.value.is_none() {
            continue;
        }
        let mut changed = false;
        let mut new_identity: Option<String> = None;
        let mut context_identity: Option<(String, String)> = None;
        match entry.kind.as_str() {
            "subtitle" => {
                if let Some(Value::Object(object)) = entry.value.as_mut()
                    && let Some(Value::String(text)) = object.get_mut("video")
                    && let Some(new) = mapping.get(text.as_str())
                {
                    *text = (*new).into();
                    new_identity = Some((*new).into());
                    changed = true;
                }
            }
            "context" => {
                let old_identity = entry.identity.as_str().map(str::to_owned);
                if let Some(Value::Object(object)) = entry.value.as_mut()
                    && let Some(Value::String(text)) = object.get_mut("path")
                    && let Some(new) = mapping.get(text.as_str())
                {
                    *text = (*new).into();
                    let page = object
                        .get("page")
                        .and_then(Value::as_str)
                        .unwrap_or("video");
                    let cue = object.get("cue").cloned().unwrap_or(Value::Null);
                    let new_identity =
                        hash(&json!(["cloud-material", page, *new, cue]).to_string());
                    if let Some(old_identity) = old_identity {
                        context_identity = Some((old_identity, new_identity.clone()));
                    }
                    if object.contains_key("context") {
                        object.insert("context".into(), json!(new_identity.clone()));
                    }
                    entry.identity = json!(new_identity);
                    changed = true;
                }
            }
            "setting" if entry.identity.as_str() == Some("last_video_position") => {
                if let Some(Value::String(raw)) = entry.value.as_mut()
                    && let Ok(mut position) = serde_json::from_str::<Value>(raw)
                    && let Some(path) = position["path"].as_str()
                    && let Some(new) = mapping.get(path)
                {
                    position["path"] = json!(*new);
                    *raw = position.to_string();
                    changed = true;
                }
            }
            _ => {
                if let Some(value) = entry.value.as_mut() {
                    changed = remap_row_refs(&entry.kind, value, &mapping);
                }
            }
        }
        if changed {
            entry.version = bump_repair_version(&entry.version);
            if let Some(new_identity) = new_identity {
                entry.identity = json!(new_identity);
                subtitle_moves.push((key.clone(), entity_key("subtitle", &entry.identity)));
            }
            if let Some((old_context, new_context)) = context_identity {
                context_moves.push((
                    key,
                    entity_key("context", &json!(new_context)),
                    old_context,
                    new_context,
                ));
            }
        }
    }
    if !context_moves.is_empty() {
        let context_map: BTreeMap<String, String> = context_moves
            .iter()
            .map(|(_, _, old, new)| (old.clone(), new.clone()))
            .collect();
        for entry in records
            .values_mut()
            .filter(|entry| entry.kind == "ai_records" && entry.value.is_some())
        {
            let Some(Value::Object(row)) = entry.value.as_mut() else {
                continue;
            };
            if row.get("kind").and_then(Value::as_str) != Some("chat") {
                continue;
            }
            let Some(Value::String(raw)) = row.get_mut("payload") else {
                continue;
            };
            let Ok(mut payload) = serde_json::from_str::<Value>(raw) else {
                continue;
            };
            let Some(context) = payload["context"].as_str() else {
                continue;
            };
            let Some(new) = context_map.get(context) else {
                continue;
            };
            payload["context"] = json!(new);
            *raw = payload.to_string();
            entry.version = bump_repair_version(&entry.version);
        }
    }
    for (old_key, new_key, _, _) in context_moves {
        if old_key == new_key {
            continue;
        }
        let Some(entry) = records.remove(&old_key) else {
            continue;
        };
        let replace = records
            .get(&new_key)
            .is_none_or(|existing| entry.version > existing.version);
        if replace {
            records.insert(new_key, entry);
        }
    }
    for (old_key, new_key) in subtitle_moves {
        if old_key == new_key {
            continue;
        }
        let Some(entry) = records.remove(&old_key) else {
            continue;
        };
        let replace = records
            .get(&new_key)
            .is_none_or(|existing| entry.version > existing.version);
        if replace {
            records.insert(new_key, entry);
        }
    }
    Ok(())
}

fn repair_dependencies(state: &mut Envelope) -> Result<()> {
    let mut changes = vec![];
    for entry in state
        .records
        .values()
        .filter(|e| e.kind == "listening_audios" && e.value.is_some())
    {
        let row = entry
            .value
            .as_ref()
            .unwrap()
            .as_object()
            .context("音频实体无效")?;
        let parent = entity_key("listening_practices", &json!([text(row, "practice_id")]));
        let Some(group) = state.records.get(&parent) else {
            anyhow::bail!("同步音频缺少练习组");
        };
        if group.value.is_some() {
            continue;
        }
        if entry.version <= group.version {
            changes.push((
                entity_key(&entry.kind, &entry.identity),
                Entry {
                    value: None,
                    version: group.version.clone(),
                    ..entry.clone()
                },
            ));
        } else {
            let group_id = "cloud-recovered-audio";
            let version = Version {
                modified_ms: entry
                    .version
                    .modified_ms
                    .checked_add(1)
                    .context("同步时间溢出")?,
                device: "dependency-repair".into(),
                sequence: 0,
            };
            let group = Entry {
                kind: "listening_practices".into(),
                identity: json!([group_id]),
                version: version.clone(),
                value: Some(
                    json!({"id":group_id,"name":"同步恢复的音频","created_at":chrono::DateTime::from_timestamp_millis(version.modified_ms).context("同步时间无效")?.format("%Y-%m-%d %H:%M:%S").to_string()}),
                ),
            };
            changes.push((entity_key(&group.kind, &group.identity), group));
            let mut value = entry.value.clone().unwrap();
            value["practice_id"] = json!(group_id);
            changes.push((
                entity_key(&entry.kind, &entry.identity),
                Entry {
                    value: Some(value),
                    version,
                    ..entry.clone()
                },
            ));
        }
    }
    for (key, entry) in changes {
        state.records.insert(key, entry);
    }
    repair_derived(state)?;
    Ok(())
}
fn repair_derived(state: &mut Envelope) -> Result<()> {
    let mut video_paths = BTreeSet::new();
    let mut book_paths = BTreeSet::new();
    for entry in state.records.values().filter(|e| e.value.is_some()) {
        let value = entry.value.as_ref().unwrap();
        if entry.kind == "video" {
            let video: crate::video_library::Video = serde_json::from_value(value.clone())?;
            video_paths.insert(video.path.to_string_lossy().into_owned());
            if let Some(series) = video.series {
                for part in series.parts {
                    if let Some(path) = part.path {
                        video_paths.insert(path.to_string_lossy().into_owned());
                    }
                }
            }
        }
        if entry.kind == "book" {
            book_paths.insert(value["path"].as_str().context("书籍路径无效")?.to_string());
        }
    }
    let parent_key = |kind: &str, id: &str| -> Option<String> {
        let (table, id) = match kind {
            "word" => ("words", id.strip_prefix("word/")?),
            "clip" => ("clip_cards", id),
            "video" => ("video_clips", id),
            "sentence" => ("sentence_cards", id),
            "ai" => ("ai_cards", id),
            _ => return None,
        };
        Some(entity_key(table, &json!([id])))
    };
    let latest_delete = state
        .records
        .values()
        .filter(|e| e.value.is_none())
        .map(|e| e.version.modified_ms)
        .max()
        .unwrap_or(0);
    let mut changes = vec![];
    for (key, entry) in state.records.iter().filter(|(_, e)| e.value.is_some()) {
        let value = entry.value.as_ref().unwrap();
        let remove = match entry.kind.as_str() {
            "subtitle" => !video_paths.contains(value["video"].as_str().unwrap_or("")),
            "context" => {
                let path = value["path"].as_str().unwrap_or("");
                !video_paths.contains(path) && !book_paths.contains(path)
            }
            "setting" => {
                let name = entry.identity.as_str().unwrap_or("");
                if ["pdf_current", "last_video_position"].contains(&name) {
                    let parsed: Value =
                        serde_json::from_str(value.as_str().context("阅读位置无效")?)?;
                    let path = parsed["path"].as_str().unwrap_or("");
                    if name == "pdf_current" {
                        !book_paths.contains(path)
                    } else {
                        !video_paths.contains(path)
                    }
                } else {
                    false
                }
            }
            "review_schedule" => parent_key(
                value["card_kind"].as_str().unwrap_or(""),
                value["card_id"].as_str().unwrap_or(""),
            )
            .is_some_and(|k| state.records.get(&k).is_none_or(|p| p.value.is_none())),
            "discover_favorites" => value["key"]
                .as_str()
                .and_then(|s| s.split_once(':'))
                .and_then(|(kind, id)| parent_key(kind, id))
                .is_some_and(|k| state.records.get(&k).is_none_or(|p| p.value.is_none())),
            "audio_stars" | "audio_stats" => {
                let audio = value["audio_id"].as_str().unwrap_or("");
                state
                    .records
                    .get(&entity_key("listening_audios", &json!([audio])))
                    .is_none_or(|parent| parent.value.is_none())
            }
            _ => false,
        };
        if remove {
            let version = Version {
                modified_ms: entry
                    .version
                    .modified_ms
                    .max(latest_delete)
                    .checked_add(1)
                    .context("同步时间溢出")?,
                device: "dependency-repair".into(),
                sequence: 0,
            };
            changes.push((
                key.clone(),
                Entry {
                    value: None,
                    version,
                    ..entry.clone()
                },
            ));
        }
    }
    for (key, entry) in changes {
        state.records.insert(key, entry);
    }
    Ok(())
}

fn envelope_object_keys(envelope: &Envelope) -> BTreeSet<String> {
    envelope
        .files
        .values()
        .flat_map(|file| file.chunks.iter().map(|chunk| chunk.key.clone()))
        .collect()
}

fn snapshot(state: &Envelope) -> Result<(Snapshot, BTreeMap<String, String>)> {
    let mut manifest = Manifest {
        version: 2,
        id: id(),
        created_at: chrono::Utc::now().to_rfc3339(),
        data: TABLES
            .iter()
            .map(|spec| (spec.name.to_string(), vec![]))
            .collect(),
        files: BTreeMap::new(),
        sources: BTreeMap::new(),
        sidecars: BTreeMap::new(),
        origins: BTreeMap::new(),
        library: Some(LibraryState::default()),
    };
    for entry in state.records.values().filter(|e| e.value.is_some()) {
        let value = entry.value.clone().unwrap();
        if let Some(rows) = manifest.data.get_mut(&entry.kind) {
            let row = value.as_object().context("同步资料行无效")?;
            let spec = table_spec(&entry.kind).context("同步资料类型无效")?;
            ensure!(
                row.keys().all(|k| spec.columns.contains(&k.as_str()))
                    && spec.identity(row) == entry.identity,
                "同步资料字段或主键不一致"
            );
            rows.push(row.clone());
            continue;
        }
        let library = manifest.library.as_mut().unwrap();
        match entry.kind.as_str() {
            "video" => {
                let mut video: crate::video_library::Video = serde_json::from_value(value)?;
                ensure!(entry.identity == json!(video.id), "同步视频标识无效");
                if !video.group.is_empty()
                    && state
                        .records
                        .get(&entity_key(
                            "video_group",
                            &json!(video.group.to_lowercase()),
                        ))
                        .is_some_and(|group| group.value.is_none())
                {
                    video.group.clear();
                }
                library
                    .videos
                    .get_or_insert_with(Collection::default)
                    .items
                    .push(video);
            }
            "video_group" => {
                let name = value.as_str().context("同步视频分组名称无效")?;
                ensure!(
                    crate::video_library::valid_group(name)
                        && entry.identity == json!(name.to_lowercase()),
                    "同步视频分组标识无效"
                );
                library
                    .videos
                    .get_or_insert_with(Collection::default)
                    .groups
                    .push(name.into());
            }
            "book" => library.books.push(serde_json::from_value(value)?),
            "subtitle" => library.subtitles.push(serde_json::from_value(value)?),
            "context" => library.contexts.push(serde_json::from_value(value)?),
            "setting" => {
                let key = entry.identity.as_str().context("同步设置标识无效")?;
                // Early light-backup builds briefly wrote local playback progress
                // into the sync envelope. Ignore that historical entity instead
                // of rejecting the whole sync head.
                if key == "video_progress_v1" {
                    continue;
                }
                ensure!(
                    safe_setting_sync(key)
                        && !key.starts_with("chat_draft_")
                        && ![
                            "last_page",
                            "navigation_open",
                            "library_group",
                            "last_listening_audio"
                        ]
                        .contains(&key),
                    "同步包含不允许的设置"
                );
                library
                    .settings
                    .insert(key.into(), value.as_str().context("同步设置值无效")?.into());
            }
            _ => anyhow::bail!("同步包含未知资料类型"),
        }
    }
    if let Some(videos) = manifest
        .library
        .as_mut()
        .and_then(|library| library.videos.as_mut())
    {
        // Older sync heads can have memberships without separate group records.
        videos.sync_groups();
    }
    let mut words = BTreeMap::new();
    for (index, row) in manifest
        .data
        .get_mut("words")
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        let id = (index + 1).to_string();
        words.insert(format!("word/{}", text(row, "word")), id.clone());
        row.insert("id".into(), json!(index + 1));
    }
    map_word_links(&mut manifest.data, &words)?;
    let mut references = BTreeMap::<String, String>::new();
    let mut sources = BTreeMap::new();
    map_manifest(&mut manifest, |uri| {
        if let Some(url) = state.sources.get(uri) {
            sources.insert(uri.into(), url.clone());
            return Ok(uri.into());
        }
        ensure!(state.files.contains_key(uri), "同步缺少附件描述");
        let next = format!("media:{}", references.len());
        Ok(references.entry(uri.into()).or_insert(next).clone())
    })?;
    manifest.sources = sources;
    let mut attachments = BTreeMap::new();
    for (stable, reference) in &references {
        let file = state.files.get(stable).context("同步附件无效")?.clone();
        let base = blob(&file);
        ensure!(
            *stable == base || stable.starts_with(&format!("{base}#")),
            "同步附件摘要标识不一致"
        );
        manifest.files.insert(
            reference.clone(),
            format!(
                "{}.{}",
                reference.trim_start_matches("media:"),
                file.extension
            ),
        );
        attachments.insert(reference.clone(), file);
    }
    Ok((
        Snapshot {
            format_version: 3,
            manifest,
            attachments,
        },
        references,
    ))
}
fn map_word_links(
    data: &mut BTreeMap<String, Vec<Row>>,
    words: &BTreeMap<String, String>,
) -> Result<()> {
    if let Some(rows) = data.get_mut("review_schedule") {
        rows.retain_mut(|r| {
            if text(r, "card_kind") != "word" {
                return true;
            }
            if let Some(id) = words.get(&text(r, "card_id")) {
                r.insert("card_id".into(), json!(id));
                true
            } else {
                false
            }
        });
    }
    if let Some(rows) = data.get_mut("discover_favorites") {
        rows.retain_mut(|r| {
            let key = text(r, "key");
            let Some(word) = key.strip_prefix("word:") else {
                return true;
            };
            let Some(id) = words.get(word) else {
                return false;
            };
            r.insert("key".into(), json!(format!("word:{id}")));
            if let Ok(mut payload) = serde_json::from_str::<Value>(&text(r, "payload")) {
                payload["id"] = json!(id);
                r.insert("payload".into(), json!(payload.to_string()));
            }
            true
        });
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct SyncResult {
    pub applied: usize,
    pub deleted: usize,
    pub uploaded_bytes: u64,
    pub summary: String,
}

pub(super) fn validate_cloud_head(session: &Session<'_>, head: &cloud::Remote) -> Result<()> {
    let mut envelope: Envelope = serde_json::from_slice(&session.remote_bytes(head)?)?;
    ensure!(envelope.format_version == 3, "同步格式不支持");
    ensure!(
        envelope_object_keys(&envelope) == head.objects,
        "同步附件索引与清单不一致，已停止清理"
    );
    normalize_video_duplicates(&mut envelope)?;
    let (mut view, _) = snapshot(&envelope)?;
    session.validate_snapshot(&mut view)?;
    Ok(())
}

impl Storage {
    pub fn synchronize(
        &self,
        lib: &Library,
        cancel: &Cancel,
        progress: impl Fn(UploadProgress) + Send + Sync + 'static,
    ) -> Result<SyncResult> {
        let reporter = Arc::new(UploadReporter::new(progress));
        reporter.update(true, |_| {});
        let session = Session::new(self, cancel)?;
        session.verify_cas()?;
        let vault = session.mutate(|c| Ok(c.vault_id.clone()))?;
        let scope = format!("{}:{vault}", session.scope());
        lib.db()?.execute(
            "UPDATE cloud_sync_identity SET tracking=1 WHERE singleton=1",
            [],
        )?;
        let mut uploaded_bytes = 0;
        for attempt in 0..8 {
            check_cancel(cancel)?;
            reporter.update(true, |p| {
                p.stage = UploadStage::Preparing;
                p.current_name = if attempt == 0 {
                    "正在比较变更并校验云端资料…".into()
                } else {
                    "检测到同时修改，正在合并并重试…".into()
                };
                p.bytes_sent = 0;
                p.bytes_total = 0;
                p.bytes_reused = 0;
                p.files_done = 0;
                p.files_total = 0;
            });
            let (catalog, _) = session.catalog()?;
            ensure!(catalog.vault_id == vault, "云资料库已重建，请重新同步");
            let head = catalog.sync_head.clone();
            let local = match capture(lib, &scope, cancel) {
                Ok(local) => local,
                Err(error) if error.to_string().contains("SYNC_LOCAL_CHANGED") => continue,
                Err(error) => return Err(error),
            };
            let read_pin = if let Some(head) = &head {
                let pin = id();
                let pinned = session.mutate(|c| {
                    if c.sync_head.as_ref() != Some(head) {
                        return Ok(false);
                    }
                    c.pins.insert(
                        pin.clone(),
                        cloud::Pin {
                            expires_at: (chrono::Utc::now() + chrono::Duration::hours(24))
                                .to_rfc3339(),
                            objects: head.objects.clone(),
                            snapshot: Some(head.key.clone()),
                        },
                    );
                    Ok(true)
                })?;
                if !pinned {
                    continue;
                }
                Some(pin)
            } else {
                None
            };
            let remote_result = (|| -> Result<Envelope> {
                let mut remote = if let Some(head) = &head {
                    serde_json::from_slice::<Envelope>(&session.remote_bytes(head)?)?
                } else {
                    Envelope {
                        format_version: 3,
                        ..Default::default()
                    }
                };
                if let Some(head) = &head {
                    // Validate the old head against the objects it actually
                    // declared, before duplicate normalization rewrites refs.
                    ensure!(
                        envelope_object_keys(&remote) == head.objects,
                        "同步附件索引与清单不一致"
                    );
                }
                normalize_video_duplicates(&mut remote)?;
                let (mut remote_snapshot, _) = snapshot(&remote)?;
                session.validate_snapshot(&mut remote_snapshot)?;
                Ok(remote)
            })();
            let remote = match remote_result {
                Ok(remote) => remote,
                Err(error) => {
                    if let Some(pin) = &read_pin {
                        session.release(pin);
                    }
                    return Err(error);
                }
            };
            let mut state = merge(local.envelope.clone(), remote.clone())?;
            normalize_video_duplicates(&mut state)?;
            let root = lib
                .root
                .join("media")
                .join(format!("cloud-sync-stage-{}", id()));
            fs::create_dir_all(&root)?;
            let operation = (|| -> Result<Option<SyncResult>> {
                reporter.update(true, |p| p.current_name = "正在整理并校验所需附件…".into());
                let (mut prepared, refs) = apply::prepare(&session, &state, &local, &root)?;
                // Apply the merged state locally before publishing a new cloud
                // head: a failed/cancelled apply must never leave remote ahead.
                let (applied, deleted) =
                    match apply::run(lib, &scope, &local, &state, &prepared, &refs, cancel) {
                        Ok(count) => count,
                        Err(error) if error.to_string().contains("SYNC_LOCAL_CHANGED") => {
                            return Ok(None);
                        }
                        Err(error) => return Err(error),
                    };
                // From now on concurrency checks must use the committed post-apply
                // baseline; the pre-apply fingerprint necessarily changed.
                let applied_fingerprint = fingerprint(lib)?;
                let changed = head.is_none()
                    || state.records != remote.records
                    || state.aliases != remote.aliases
                    || state.files != remote.files
                    || state.sources != remote.sources;
                if changed {
                    let pin = session.allocate(&mut prepared.snapshot)?;
                    session.send_prepared(&prepared, &reporter)?;
                    uploaded_bytes += reporter.sent();
                    session.validate_snapshot(&mut prepared.snapshot)?;
                    state.files = refs
                        .iter()
                        .map(|(stable, reference)| {
                            (
                                stable.clone(),
                                prepared.snapshot.attachments[reference].clone(),
                            )
                        })
                        .collect();
                    state.sources = prepared.snapshot.manifest.sources.clone();
                    reporter.update(true, |p| p.stage = UploadStage::Publishing);
                    // Do not commit a new cloud head if the local library changed
                    // after this attempt captured/merged it (for example an edit
                    // made while the network was busy).
                    if fingerprint(lib)? != applied_fingerprint {
                        session.release(&pin);
                        return Ok(None);
                    }
                    let new = session.put_remote(
                        "sync",
                        &id(),
                        serde_json::to_vec(&state)?,
                        cloud::object_keys(&prepared.snapshot),
                    )?;
                    let committed = session.mutate(|c| {
                        if c.sync_head != head {
                            return Ok(false);
                        }
                        ensure!(c.pins.contains_key(&pin), "同步上传任务已过期，请重新同步");
                        c.sync_head = Some(new.clone());
                        c.pins.remove(&pin);
                        if let Some(pin) = &read_pin {
                            c.pins.remove(pin);
                        }
                        Ok(true)
                    })?;
                    if !committed {
                        session.release(&pin);
                        return Ok(None);
                    }
                    // A local edit can land while the synced head is being
                    // uploaded. Retry so the new head includes it instead of
                    // leaving a remote-ahead/intermediate snapshot.
                    if fingerprint(lib)? != applied_fingerprint {
                        return Ok(None);
                    }
                }
                reporter.update(true, |p| p.stage = UploadStage::Completed);
                Ok(Some(SyncResult {
                    applied,
                    deleted,
                    uploaded_bytes,
                    summary: format!(
                        "同步完成 · {} 项资料 · {} 条删除记录，冲突按最后修改时间处理",
                        applied, deleted
                    ),
                }))
            })();
            let _ = fs::remove_dir_all(&root);
            if let Some(pin) = &read_pin {
                session.release(pin);
            }
            if let Some(result) = operation? {
                return Ok(result);
            }
        }
        anyhow::bail!(
            "同步未完成：资料在比较期间发生变化，已保留本机内容；稍后点「立即同步」可继续"
        )
    }
}
