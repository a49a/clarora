PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS words (id INTEGER PRIMARY KEY AUTOINCREMENT, word TEXT NOT NULL UNIQUE, meaning TEXT NOT NULL, source TEXT NOT NULL DEFAULT 'manual', created_at TEXT NOT NULL DEFAULT (datetime('now')));
CREATE TABLE IF NOT EXISTS listening_practices (id TEXT PRIMARY KEY, name TEXT NOT NULL, note TEXT NOT NULL DEFAULT '', created_at TEXT NOT NULL DEFAULT (datetime('now')));
CREATE TABLE IF NOT EXISTS listening_audios (id TEXT PRIMARY KEY, practice_id TEXT NOT NULL, name TEXT NOT NULL, audio_uri TEXT NOT NULL, subtitle_uri TEXT NOT NULL, note TEXT NOT NULL DEFAULT '', created_at TEXT NOT NULL DEFAULT (datetime('now')), FOREIGN KEY (practice_id) REFERENCES listening_practices(id) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS audio_stars (audio_id TEXT PRIMARY KEY, created_at TEXT NOT NULL DEFAULT (datetime('now')), FOREIGN KEY (audio_id) REFERENCES listening_audios(id) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS audio_stats (audio_id TEXT PRIMARY KEY, listen_seconds REAL NOT NULL DEFAULT 0, updated_at TEXT NOT NULL DEFAULT (datetime('now')), FOREIGN KEY (audio_id) REFERENCES listening_audios(id) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS clip_cards (id TEXT PRIMARY KEY, en_text TEXT NOT NULL, zh_text TEXT, audio_uri TEXT NOT NULL, start_ms INTEGER NOT NULL, end_ms INTEGER NOT NULL, created_at TEXT NOT NULL DEFAULT (datetime('now')));
CREATE TABLE IF NOT EXISTS sentence_cards (id TEXT PRIMARY KEY, text TEXT NOT NULL, translation TEXT NOT NULL DEFAULT '', notes TEXT NOT NULL DEFAULT '', created_at TEXT NOT NULL DEFAULT (datetime('now')));
CREATE TABLE IF NOT EXISTS ai_cards (id TEXT PRIMARY KEY, question TEXT NOT NULL, answer TEXT NOT NULL, context_text TEXT NOT NULL DEFAULT '', created_at TEXT NOT NULL DEFAULT (datetime('now')));
CREATE TABLE IF NOT EXISTS review_schedule (card_kind TEXT NOT NULL, card_id TEXT NOT NULL, ease REAL NOT NULL DEFAULT 2.5, interval_days REAL NOT NULL DEFAULT 0, due_at TEXT NOT NULL DEFAULT (datetime('now')), reps INTEGER NOT NULL DEFAULT 0, lapses INTEGER NOT NULL DEFAULT 0, suspended INTEGER NOT NULL DEFAULT 0, last_graded_at TEXT, created_at TEXT NOT NULL DEFAULT (datetime('now')), PRIMARY KEY (card_kind, card_id));
CREATE TABLE IF NOT EXISTS study_stats (day TEXT PRIMARY KEY, listen_seconds REAL NOT NULL DEFAULT 0, review_count INTEGER NOT NULL DEFAULT 0, pomodoro_count INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS video_clips (id TEXT PRIMARY KEY, en_text TEXT NOT NULL, zh_text TEXT, video_uri TEXT NOT NULL, created_at TEXT NOT NULL DEFAULT (datetime('now')));
CREATE TABLE IF NOT EXISTS ai_records (id TEXT PRIMARY KEY, kind TEXT NOT NULL, payload TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS ai_records_context ON ai_records(kind, CASE WHEN json_valid(payload) THEN json_extract(payload,'$.context') END, created_at DESC);
CREATE TABLE IF NOT EXISTS app_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS discover_favorites (key TEXT PRIMARY KEY, payload TEXT NOT NULL);

CREATE TABLE IF NOT EXISTS local_credentials (name TEXT PRIMARY KEY, value TEXT NOT NULL);

CREATE TABLE IF NOT EXISTS focus_sessions (
    id TEXT PRIMARY KEY,
    ended_ms INTEGER NOT NULL,
    goal_ms INTEGER NOT NULL,
    actual_ms INTEGER NOT NULL,
    distractions INTEGER NOT NULL,
    fatigue INTEGER CHECK (fatigue BETWEEN 1 AND 3),
    review_pending INTEGER NOT NULL DEFAULT 1
);

-- One focus or pause interval inside a focus round. Open rows have ended_ms
-- NULL and checkpoint_ms is the last durable timer checkpoint; they are closed
-- at that checkpoint after an unexpected exit so offline time is never counted.
CREATE TABLE IF NOT EXISTS focus_segments (
    id TEXT PRIMARY KEY,
    round_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('focus', 'pause')),
    started_ms INTEGER NOT NULL,
    ended_ms INTEGER,
    checkpoint_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS focus_segments_round ON focus_segments(round_id, started_ms);

CREATE TABLE IF NOT EXISTS focus_notes (
    id TEXT PRIMARY KEY,
    created_ms INTEGER NOT NULL,
    body TEXT NOT NULL,
    images TEXT NOT NULL DEFAULT '[]'
);

CREATE INDEX IF NOT EXISTS focus_notes_created ON focus_notes(created_ms DESC);


-- V4 Phase B: stable source/part/instance identity. The legacy JSON settings
-- remain the read projection until B3/B4, but all new writes go through these
-- typed tables.
CREATE TABLE IF NOT EXISTS video_origins (
    platform TEXT NOT NULL,
    work_id TEXT NOT NULL,
    PRIMARY KEY (platform, work_id)
);
CREATE TABLE IF NOT EXISTS video_parts (
    platform TEXT NOT NULL,
    work_id TEXT NOT NULL,
    part_key TEXT NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    ord INTEGER NOT NULL DEFAULT 0,
    provider_media_id TEXT,
    PRIMARY KEY (platform, work_id, part_key),
    FOREIGN KEY (platform, work_id) REFERENCES video_origins(platform, work_id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS video_instances (
    instance_id TEXT PRIMARY KEY,
    platform TEXT,
    work_id TEXT,
    part_key TEXT,
    expected_sha256 TEXT,
    expected_length INTEGER,
    retention TEXT NOT NULL DEFAULT 'redownloadable' CHECK (retention IN ('redownloadable','protected')),
    provenance TEXT NOT NULL,
    attachment_id TEXT,
    locator_id TEXT,
    created_ms INTEGER NOT NULL,
    CHECK (
        (platform IS NULL AND work_id IS NULL AND part_key IS NULL)
        OR (platform IS NOT NULL AND work_id IS NOT NULL AND part_key IS NOT NULL)
    ),
    FOREIGN KEY (platform, work_id, part_key) REFERENCES video_parts(platform, work_id, part_key)
);
CREATE INDEX IF NOT EXISTS video_instances_origin ON video_instances(platform, work_id, part_key);
CREATE INDEX IF NOT EXISTS video_instances_sha ON video_instances(expected_sha256);
CREATE TABLE IF NOT EXISTS video_instance_protections (
    instance_id TEXT NOT NULL,
    claim_id TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    released_by TEXT,
    PRIMARY KEY (instance_id, claim_id),
    FOREIGN KEY (instance_id) REFERENCES video_instances(instance_id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS video_favorites (
    favorite_id TEXT PRIMARY KEY,
    legacy_id TEXT,
    origin_json TEXT,
    series_json TEXT,
    platform TEXT,
    work_id TEXT,
    merge_class TEXT NOT NULL DEFAULT 'auto' CHECK (merge_class IN ('auto','independent')),
    title TEXT NOT NULL DEFAULT '',
    created_revision TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    FOREIGN KEY (platform, work_id) REFERENCES video_origins(platform, work_id) ON DELETE SET NULL
);
CREATE INDEX IF NOT EXISTS video_favorites_origin ON video_favorites(platform, work_id);
CREATE TABLE IF NOT EXISTS video_favorite_parts (
    favorite_id TEXT NOT NULL,
    part_key TEXT NOT NULL,
    instance_id TEXT NOT NULL,
    label TEXT NOT NULL DEFAULT '',
    ord INTEGER NOT NULL DEFAULT 0,
    binding_revision TEXT NOT NULL,
    PRIMARY KEY (favorite_id, part_key, instance_id),
    FOREIGN KEY (favorite_id) REFERENCES video_favorites(favorite_id) ON DELETE CASCADE,
    FOREIGN KEY (instance_id) REFERENCES video_instances(instance_id) ON DELETE RESTRICT
);
CREATE INDEX IF NOT EXISTS video_favorite_parts_instance ON video_favorite_parts(instance_id);
CREATE TABLE IF NOT EXISTS video_favorite_groups (
    favorite_id TEXT NOT NULL,
    group_name TEXT NOT NULL,
    PRIMARY KEY (favorite_id),
    FOREIGN KEY (favorite_id) REFERENCES video_favorites(favorite_id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS video_device_state (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    device_id TEXT NOT NULL,
    active_favorite_id TEXT,
    active_part_key TEXT,
    active_instance_id TEXT,
    player_revision INTEGER NOT NULL DEFAULT 0,
    updated_ms INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS video_legacy_unresolved (
    import_namespace TEXT NOT NULL,
    kind TEXT NOT NULL,
    legacy_key TEXT NOT NULL,
    raw_sha256 TEXT NOT NULL,
    candidate TEXT NOT NULL DEFAULT '',
    error_code TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    PRIMARY KEY (import_namespace, kind, legacy_key, raw_sha256)
);
CREATE TABLE IF NOT EXISTS video_locations (
    location_id TEXT PRIMARY KEY,
    instance_id TEXT NOT NULL,
    device_path TEXT NOT NULL,
    file_sha256 TEXT,
    length INTEGER,
    available INTEGER NOT NULL DEFAULT 1,
    verified INTEGER NOT NULL DEFAULT 0,
    updated_ms INTEGER NOT NULL,
    FOREIGN KEY (instance_id) REFERENCES video_instances(instance_id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS video_locations_instance ON video_locations(instance_id);
CREATE INDEX IF NOT EXISTS video_locations_device_path ON video_locations(device_path);

CREATE TABLE IF NOT EXISTS local_commit_markers (operation_id TEXT PRIMARY KEY, created_ms INTEGER NOT NULL);

-- Audio sense-group segmentation: per-audio saved result, per-device playback
-- progress, and a durable marker for an in-flight generation job.
CREATE TABLE IF NOT EXISTS audio_sense_group_sets (
    audio_id TEXT PRIMARY KEY REFERENCES listening_audios(id) ON DELETE CASCADE,
    revision TEXT NOT NULL UNIQUE,
    schema_version INTEGER NOT NULL,
    algorithm_version INTEGER NOT NULL,
    prompt_version INTEGER NOT NULL,
    media_sha256 TEXT NOT NULL,
    duration_ms INTEGER NOT NULL,
    original_cue_sha256 TEXT,
    source TEXT NOT NULL CHECK (source IN ('native_audio', 'timed_cues')),
    provider_label TEXT NOT NULL DEFAULT '',
    model TEXT NOT NULL DEFAULT '',
    created_at_ms INTEGER NOT NULL,
    payload_json TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS audio_sense_group_progress (
    audio_id TEXT PRIMARY KEY REFERENCES audio_sense_group_sets(audio_id) ON DELETE CASCADE,
    revision TEXT NOT NULL,
    segment_index INTEGER NOT NULL CHECK (segment_index >= 0),
    position_ms INTEGER NOT NULL CHECK (position_ms >= 0),
    policy TEXT NOT NULL CHECK (policy IN ('stop', 'loop', 'advance')),
    updated_at_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS audio_sense_group_jobs (
    audio_id TEXT PRIMARY KEY REFERENCES listening_audios(id) ON DELETE CASCADE,
    job_token TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('running', 'interrupted')),
    started_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS skill_grammar_matches (
    skill_id TEXT NOT NULL,
    skill_rev TEXT NOT NULL,
    source_kind TEXT NOT NULL,
    source_key TEXT NOT NULL,
    cue_hash TEXT NOT NULL,
    matched INTEGER NOT NULL,
    span_text TEXT NOT NULL DEFAULT '',
    reason TEXT NOT NULL DEFAULT '',
    updated_ms INTEGER NOT NULL,
    PRIMARY KEY (skill_id, skill_rev, source_kind, source_key, cue_hash)
);
CREATE INDEX IF NOT EXISTS skill_grammar_matches_lookup
    ON skill_grammar_matches (skill_id, skill_rev, matched);

-- Invalidate saved and in-flight grammar verdicts when their sources change.
CREATE TABLE IF NOT EXISTS skill_grammar_cache_state (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    revision INTEGER NOT NULL
);
DELETE FROM skill_grammar_matches WHERE NOT EXISTS (SELECT 1 FROM skill_grammar_cache_state);
INSERT OR IGNORE INTO skill_grammar_cache_state VALUES (1, 0);

CREATE TRIGGER IF NOT EXISTS skill_grammar_sentence_cards_delete
AFTER DELETE ON sentence_cards
BEGIN
    DELETE FROM skill_grammar_matches WHERE source_kind = 'card' AND source_key = json_array('sentence', OLD.id);
    UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS skill_grammar_sentence_cards_update
AFTER UPDATE OF text ON sentence_cards
WHEN OLD.text IS NOT NEW.text
BEGIN
    DELETE FROM skill_grammar_matches WHERE source_kind = 'card' AND source_key = json_array('sentence', OLD.id);
    UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS skill_grammar_clip_cards_delete
AFTER DELETE ON clip_cards
BEGIN
    DELETE FROM skill_grammar_matches WHERE source_kind = 'card' AND source_key = json_array('clip', OLD.id);
    UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS skill_grammar_clip_cards_update
AFTER UPDATE OF en_text ON clip_cards
WHEN OLD.en_text IS NOT NEW.en_text
BEGIN
    DELETE FROM skill_grammar_matches WHERE source_kind = 'card' AND source_key = json_array('clip', OLD.id);
    UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS skill_grammar_ai_cards_delete
AFTER DELETE ON ai_cards
BEGIN
    DELETE FROM skill_grammar_matches WHERE source_kind = 'card' AND source_key = json_array('ai', OLD.id);
    UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS skill_grammar_ai_cards_update
AFTER UPDATE OF question ON ai_cards
WHEN OLD.question IS NOT NEW.question
BEGIN
    DELETE FROM skill_grammar_matches WHERE source_kind = 'card' AND source_key = json_array('ai', OLD.id);
    UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS skill_grammar_listening_audios_delete
AFTER DELETE ON listening_audios
BEGIN
    DELETE FROM skill_grammar_matches WHERE source_kind = 'audio' AND json_extract(source_key, '$[0]') = OLD.id;
    UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS skill_grammar_listening_audios_update
AFTER UPDATE OF subtitle_uri ON listening_audios
WHEN OLD.subtitle_uri IS NOT NEW.subtitle_uri
BEGIN
    DELETE FROM skill_grammar_matches WHERE source_kind = 'audio' AND json_extract(source_key, '$[0]') = OLD.id;
    UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1;
END;

SAVEPOINT skill_grammar_source_triggers;
DROP TRIGGER IF EXISTS skill_grammar_ai_records_delete;
DROP TRIGGER IF EXISTS skill_grammar_ai_records_update;

CREATE TRIGGER IF NOT EXISTS skill_grammar_annotation_delete
AFTER DELETE ON ai_records
WHEN OLD.kind = 'media_annotations'
BEGIN
    DELETE FROM skill_grammar_matches WHERE source_kind = 'annotation'
        AND source_key = json_array(substr(OLD.id, length('annotation:') + 1));
    UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS skill_grammar_annotation_text_update
AFTER UPDATE OF payload ON ai_records
WHEN OLD.kind = 'media_annotations' AND CASE
    WHEN OLD.payload IS NEW.payload THEN 0
    WHEN NOT json_valid(OLD.payload) OR NOT json_valid(NEW.payload) THEN 1
    ELSE coalesce(json_extract(OLD.payload, '$.cue_text'), '') IS NOT coalesce(json_extract(NEW.payload, '$.cue_text'), '')
        OR json_extract(OLD.payload, '$.quote') IS NOT json_extract(NEW.payload, '$.quote')
END
BEGIN
    DELETE FROM skill_grammar_matches WHERE source_kind = 'annotation'
        AND source_key = json_array(substr(OLD.id, length('annotation:') + 1));
    UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1;
END;

-- Older cache rows have no subtitle identity. Retire them once on upgrade.
DROP TRIGGER IF EXISTS skill_grammar_video_subtitles_insert;
DROP TRIGGER IF EXISTS skill_grammar_video_subtitles_update;
DROP TRIGGER IF EXISTS skill_grammar_video_subtitles_delete;
UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1
    AND NOT EXISTS (SELECT 1 FROM sqlite_schema WHERE name = 'skill_grammar_video_keys');
DELETE FROM skill_grammar_matches WHERE source_kind = 'video'
    AND NOT EXISTS (SELECT 1 FROM sqlite_schema WHERE name = 'skill_grammar_video_keys');
CREATE TABLE IF NOT EXISTS skill_grammar_video_keys (
    setting TEXT NOT NULL,
    path TEXT NOT NULL,
    PRIMARY KEY (setting, path)
);
CREATE INDEX IF NOT EXISTS skill_grammar_video_keys_path ON skill_grammar_video_keys(path);
CREATE INDEX IF NOT EXISTS skill_grammar_video_path ON skill_grammar_matches(json_extract(source_key, '$[0]')) WHERE source_kind = 'video';

CREATE TRIGGER IF NOT EXISTS skill_grammar_video_forget_path
AFTER DELETE ON skill_grammar_matches
WHEN OLD.source_kind = 'video'
BEGIN
    DELETE FROM skill_grammar_video_keys WHERE path = json_extract(OLD.source_key, '$[0]')
        AND NOT EXISTS (SELECT 1 FROM skill_grammar_matches WHERE source_kind = 'video'
            AND json_extract(source_key, '$[0]') = json_extract(OLD.source_key, '$[0]'));
END;

CREATE TRIGGER IF NOT EXISTS skill_grammar_track_delete
AFTER DELETE ON app_settings
WHEN (OLD.key GLOB 'video_subtitles_*' OR OLD.key GLOB 'sub:v2:*')
BEGIN
    DELETE FROM skill_grammar_matches WHERE source_kind = 'video'
        AND json_extract(source_key, '$[0]') IN (
            SELECT path FROM skill_grammar_video_keys WHERE setting = CASE
                WHEN OLD.key GLOB 'sub:v2:*' THEN 'video_subtitles_instance_' || substr(OLD.key, 8, instr(substr(OLD.key, 8), ':') - 1)
                ELSE OLD.key END
        );
    UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS skill_grammar_track_update
AFTER UPDATE ON app_settings
WHEN (OLD.key GLOB 'video_subtitles_*' OR OLD.key GLOB 'sub:v2:*') AND OLD.value IS NOT NEW.value
BEGIN
    DELETE FROM skill_grammar_matches WHERE source_kind = 'video'
        AND json_extract(source_key, '$[0]') IN (
            SELECT path FROM skill_grammar_video_keys WHERE setting = CASE
                WHEN OLD.key GLOB 'sub:v2:*' THEN 'video_subtitles_instance_' || substr(OLD.key, 8, instr(substr(OLD.key, 8), ':') - 1)
                ELSE OLD.key END
        );
    UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS skill_grammar_track_insert
AFTER INSERT ON app_settings
WHEN (NEW.key GLOB 'video_subtitles_*' OR NEW.key GLOB 'sub:v2:*')
BEGIN
    DELETE FROM skill_grammar_matches WHERE source_kind = 'video'
        AND json_extract(source_key, '$[0]') IN (
            SELECT path FROM skill_grammar_video_keys WHERE setting = CASE
                WHEN NEW.key GLOB 'sub:v2:*' THEN 'video_subtitles_instance_' || substr(NEW.key, 8, instr(substr(NEW.key, 8), ':') - 1)
                ELSE NEW.key END
        );
    UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1;
END;

RELEASE skill_grammar_source_triggers;

-- Local deletion markers contain path hashes. DeletePlan invalidates the specific
-- source in the same transaction. Marker changes still fence in-flight scans.
DROP TRIGGER IF EXISTS skill_grammar_video_locations_delete;
DROP TRIGGER IF EXISTS skill_grammar_video_locations_update;
DROP TRIGGER IF EXISTS skill_grammar_video_favorites_delete;
DROP TRIGGER IF EXISTS skill_grammar_deleted_local_media;
DROP TRIGGER IF EXISTS skill_grammar_deleted_local_media_insert;
CREATE TRIGGER IF NOT EXISTS skill_grammar_video_locations_delete
AFTER DELETE ON video_locations
BEGIN
    DELETE FROM skill_grammar_matches WHERE source_kind = 'video' AND json_extract(source_key, '$[0]') = OLD.device_path;
    UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS skill_grammar_video_locations_update
AFTER UPDATE OF device_path ON video_locations
WHEN OLD.device_path IS NOT NEW.device_path
BEGIN
    DELETE FROM skill_grammar_matches WHERE source_kind = 'video' AND json_extract(source_key, '$[0]') = OLD.device_path;
    UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS skill_grammar_video_favorites_delete
BEFORE DELETE ON video_favorites
BEGIN
    DELETE FROM skill_grammar_matches WHERE source_kind = 'video'
        AND json_extract(source_key, '$[0]') IN (
            SELECT l.device_path FROM video_locations l JOIN video_favorite_parts p USING(instance_id)
            WHERE p.favorite_id = OLD.favorite_id
        );
    UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS skill_grammar_deleted_local_media
AFTER UPDATE OF value ON app_settings
WHEN OLD.key = 'deleted_local_media_v1' AND OLD.value IS NOT NEW.value
BEGIN
    UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1;
END;

CREATE TRIGGER IF NOT EXISTS skill_grammar_deleted_local_media_insert
AFTER INSERT ON app_settings
WHEN NEW.key = 'deleted_local_media_v1'
BEGIN
    UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1;
END;
