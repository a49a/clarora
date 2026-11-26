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
    body TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS focus_notes_created ON focus_notes(created_ms DESC);
