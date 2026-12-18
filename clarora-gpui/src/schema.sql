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
