//! Opt-in, device-local UI telemetry. The worker owns all SQLite writes.
use chrono::Utc;
use flate2::{Compression, write::GzEncoder};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::VecDeque,
    io::Write,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use uuid::Uuid;

const TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const INTERVAL: Duration = Duration::from_secs(60);
const MAX_BODY: usize = 60 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_millis(800);
const SHUTDOWN_FLUSH_TIMEOUT: Duration = Duration::from_millis(500);
const BACKOFF_SECS: [u64; 5] = [30, 120, 600, 3600, 21600];

pub fn viewport_bucket(width: f32) -> &'static str {
    match width {
        w if w < 1024. => "lt_1024",
        w if w < 1280. => "1024_1279",
        w if w < 1440. => "1280_1439",
        w if w < 1800. => "1440_1799",
        _ => "gte_1800",
    }
}

fn forced_off() -> bool {
    override_disabled(
        std::env::var("CLARORA_NO_TELEMETRY").ok().as_deref(),
        std::env::var("DO_NOT_TRACK").ok().as_deref(),
    )
}

fn override_disabled(no_telemetry: Option<&str>, dnt: Option<&str>) -> bool {
    no_telemetry == Some("1") || dnt == Some("1")
}

fn endpoint() -> Option<String> {
    std::env::var("CLARORA_TELEMETRY_URL")
        .ok()
        .or_else(|| option_env!("CLARORA_TELEMETRY_URL").map(str::to_owned))
        .filter(|url| !url.trim().is_empty())
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Name {
    AppSessionStart,
    PageEnter,
    PageLeave,
    LayoutChange,
    UiAction,
    EmptyStateAction,
    ModalOrPanel,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Context {
    install_id: String,
    session_id: String,
    platform: String,
    app_version: String,
    ui_lang: String,
    theme: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Event {
    event_id: String,
    name: Name,
    screen: String,
    occurred_at: String,
    props: Value,
}

#[derive(Serialize, Deserialize)]
struct Pending {
    context: Context,
    event: Event,
}

#[derive(Serialize)]
struct Envelope<'a> {
    schema_version: u8,
    #[serde(flatten)]
    context: &'a Context,
    events: &'a [Event],
}

fn uuid() -> String {
    Uuid::new_v4().to_string()
}

const SCREENS: &[&str] = &[
    "",
    "discover",
    "flashcard",
    "listening",
    "video",
    "speaking",
    "writing",
    "library",
    "pdf",
    "ocr",
    "saved",
    "stats",
    "meditation",
    "settings",
    "sentences",
    "plan",
    "skills",
    "assistant",
];

// Only explicit schema fields and enumerated strings may enter the store.
// Never accept arbitrary text, even if it happens to match the wire regex.
fn valid_props(props: &Value) -> bool {
    let Some(object) = props.as_object() else {
        return false;
    };
    if props.to_string().len() > 2048 {
        return false;
    }
    object.iter().all(|(key, value)| match key.as_str() {
        "screen" | "initial_screen" | "next_screen" | "from_screen" => {
            value.as_str().is_some_and(|v| SCREENS.contains(&v))
        }
        "viewport_bucket" | "previous_viewport_bucket" => matches!(
            value.as_str(),
            Some("lt_1024" | "1024_1279" | "1280_1439" | "1440_1799" | "gte_1800")
        ),
        "nav_source" => matches!(
            value.as_str(),
            Some("sidebar_click" | "shortcut" | "back_stack" | "other")
        ),
        "control" => matches!(
            value.as_str(),
            Some("sidebar" | "assistant_panel" | "viewport")
        ),
        "panel" => matches!(
            value.as_str(),
            Some("assistant" | "dictionary" | "shortcuts")
        ),
        "action" => matches!(
            value.as_str(),
            Some(
                "audio.blind_mode"
                    | "audio.ab_clip"
                    | "audio.clip_save"
                    | "video.clip_save"
                    | "video.sub_toggle"
                    | "flashcard.grade"
                    | "assistant.open"
                    | "dict.lookup"
                    | "search.open"
            )
        ),
        "sidebar_open" | "open" | "has_ai_configured" | "has_cloud_configured" => {
            value.is_boolean()
        }
        "duration_ms" => value.as_u64().is_some(),
        _ => false,
    })
}

struct Shared {
    enabled: AtomicBool,
    generation: AtomicU64,
    shutting_down: AtomicBool,
    preview_revision: AtomicU64,
    preview: Mutex<VecDeque<String>>,
}

enum Message {
    Track(u64, Event, &'static str, bool),
    Enable(bool, mpsc::Sender<bool>),
    Reset(mpsc::Sender<bool>),
    Shutdown,
}

pub struct Client {
    shared: Arc<Shared>,
    sender: Option<SyncSender<Message>>,
    worker: Option<JoinHandle<()>>,
    control_lock: Mutex<()>,
    pending_send: Mutex<Option<JoinHandle<()>>>,
    forced_off: bool,
    has_endpoint: bool,
}

impl Default for Client {
    fn default() -> Self {
        // Separate from Clarora-GPUI, the default synced Library root.
        let path = dirs::data_local_dir()
            .map(|dir| dir.join("Clarora-Telemetry").join("telemetry.sqlite"));
        Self::start(path, endpoint(), forced_off())
    }
}

impl Client {
    pub fn disabled() -> Self {
        Self::start(None, None, true)
    }

    pub fn new(path: PathBuf) -> Self {
        Self::start(Some(path), endpoint(), forced_off())
    }

    fn start(path: Option<PathBuf>, endpoint: Option<String>, forced_off: bool) -> Self {
        let shared = Arc::new(Shared {
            enabled: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            shutting_down: AtomicBool::new(false),
            preview_revision: AtomicU64::new(0),
            preview: Mutex::new(VecDeque::new()),
        });
        let mut client = Self {
            shared: shared.clone(),
            sender: None,
            worker: None,
            control_lock: Mutex::new(()),
            pending_send: Mutex::new(None),
            forced_off,
            has_endpoint: endpoint.is_some(),
        };
        let Some(path) = path else { return client };
        let disabled_marker = path.with_extension("disabled");
        let (sender, receiver) = mpsc::sync_channel(256);
        let (ready, initialized) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("clarora-telemetry".into())
            .spawn(move || {
                let store = Store::open(path);
                let Ok(store) = store else {
                    let _ = ready.send(false);
                    return;
                };
                let enabled = !forced_off
                    && matches!(disabled_marker.try_exists(), Ok(false))
                    && store.meta("enabled").as_deref() == Some("1");
                if !enabled {
                    let _ = store.clear();
                }
                let install = if enabled {
                    store.install_id().ok()
                } else {
                    None
                };
                shared.enabled.store(install.is_some(), Ordering::Release);
                store.refresh_preview(&shared);
                let _ = ready.send(true);
                let http = endpoint.as_deref().and_then(HttpSender::new);
                let (backoff, retry_at) = if enabled {
                    store.load_backoff()
                } else {
                    (0, None)
                };
                Worker {
                    store,
                    disabled_marker,
                    shared,
                    endpoint,
                    http,
                    install,
                    session: uuid(),
                    backoff,
                    retry_at,
                    last_flush: Instant::now(),
                }
                .run(receiver);
            });
        if let Ok(worker) = worker
            && initialized.recv() == Ok(true)
        {
            client.sender = Some(sender);
            client.worker = Some(worker);
        }
        client
    }

    pub fn enabled(&self) -> bool {
        self.shared.enabled.load(Ordering::Acquire)
    }

    pub fn forced_off(&self) -> bool {
        self.forced_off
    }
    pub fn has_endpoint(&self) -> bool {
        self.has_endpoint
    }

    pub fn set_enabled(&self, enabled: bool) -> bool {
        let _control = self.control_lock.lock().unwrap();
        self.request_change(Some(enabled))
            .is_some_and(|result| result.recv() == Ok(true))
    }

    pub fn reset_install_id(&self) -> bool {
        let _control = self.control_lock.lock().unwrap();
        self.request_change(None)
            .is_some_and(|result| result.recv() == Ok(true))
    }

    /// None resets the installation ID. The UI serializes requests until acknowledgement.
    pub fn request_change(&self, enabled: Option<bool>) -> Option<Receiver<bool>> {
        if (enabled == Some(true) && self.forced_off) || (enabled.is_none() && !self.enabled()) {
            return None;
        }
        if enabled != Some(true) {
            self.shared.enabled.store(false, Ordering::Release);
            self.shared.generation.fetch_add(1, Ordering::AcqRel);
            self.shared.preview.lock().unwrap().clear();
            self.shared.preview_revision.fetch_add(1, Ordering::Release);
        }
        let (ack, result) = mpsc::channel();
        let message = match enabled {
            Some(value) => Message::Enable(value, ack),
            None => Message::Reset(ack),
        };
        let sender = self.sender.as_ref()?;
        match sender.try_send(message) {
            Ok(()) => {}
            Err(mpsc::TrySendError::Disconnected(_)) => return None,
            Err(mpsc::TrySendError::Full(message)) => {
                let sender = sender.clone();
                let task = thread::Builder::new()
                    .spawn(move || {
                        let _ = sender.send(message);
                    })
                    .ok()?;
                *self.pending_send.lock().unwrap() = Some(task);
            }
        }
        Some(result)
    }

    pub fn preview_revision(&self) -> u64 {
        self.shared.preview_revision.load(Ordering::Acquire)
    }

    pub fn recent_json_preview(&self, limit: usize) -> Vec<String> {
        self.shared
            .preview
            .lock()
            .unwrap()
            .iter()
            .take(limit)
            .cloned()
            .collect()
    }

    pub fn track(&self, name: Name, screen: &str, props: Value, ui_lang: &'static str, dark: bool) {
        let generation = self.shared.generation.load(Ordering::Acquire);
        if !self.enabled()
            || self.shared.shutting_down.load(Ordering::Acquire)
            || !SCREENS.contains(&screen)
            || !valid_props(&props)
        {
            return;
        }
        let Some(sender) = &self.sender else { return };
        let event = Event {
            event_id: uuid(),
            name,
            screen: screen.to_owned(),
            occurred_at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            props,
        };
        let _ = sender.try_send(Message::Track(generation, event, ui_lang, dark));
    }

    pub fn shutdown(&mut self) {
        self.shared.shutting_down.store(true, Ordering::Release);
        // The UI serializes controls. Never let shutdown overtake a queued opt-out.
        if let Some(task) = self.pending_send.get_mut().unwrap().take() {
            let _ = task.join();
        }
        if let Some(sender) = self.sender.take() {
            let _ = sender.send(Message::Shutdown);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct Store(Connection);

impl Store {
    fn open(path: PathBuf) -> anyhow::Result<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let db = Connection::open(path)?;
        db.execute_batch("
            PRAGMA secure_delete = ON;
            CREATE TABLE IF NOT EXISTS telemetry_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
            INSERT OR IGNORE INTO telemetry_meta VALUES ('enabled', '0');
            CREATE TABLE IF NOT EXISTS pending_events(event_id TEXT PRIMARY KEY, payload TEXT NOT NULL, created_ms INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS recent_preview(id INTEGER PRIMARY KEY AUTOINCREMENT, payload TEXT NOT NULL, created_ms INTEGER NOT NULL);
        ")?;
        let store = Self(db);
        store.prune()?;
        Ok(store)
    }

    fn meta(&self, key: &str) -> Option<String> {
        self.0
            .query_row(
                "SELECT value FROM telemetry_meta WHERE key=?1",
                [key],
                |r| r.get(0),
            )
            .ok()
    }

    fn set_meta(&self, key: &str, value: &str) -> rusqlite::Result<()> {
        self.0.execute(
            "INSERT OR REPLACE INTO telemetry_meta VALUES (?1, ?2)",
            [key, value],
        )?;
        Ok(())
    }

    fn install_id(&self) -> rusqlite::Result<String> {
        if let Some(id) = self.meta("install_id") {
            return Ok(id);
        }
        let id = uuid();
        self.set_meta("install_id", &id)?;
        Ok(id)
    }

    fn disable(&self) -> rusqlite::Result<()> {
        let tx = self.0.unchecked_transaction()?;
        tx.execute(
            "UPDATE telemetry_meta SET value='0' WHERE key='enabled'",
            [],
        )?;
        tx.execute_batch("DELETE FROM pending_events; DELETE FROM recent_preview; DELETE FROM telemetry_meta WHERE key IN ('install_id','backoff','next_retry_at_ms');")?;
        tx.commit()
    }

    fn clear(&self) -> rusqlite::Result<()> {
        let tx = self.0.unchecked_transaction()?;
        tx.execute_batch("DELETE FROM pending_events; DELETE FROM recent_preview; DELETE FROM telemetry_meta WHERE key IN ('install_id','backoff','next_retry_at_ms');")?;
        tx.commit()
    }

    fn load_backoff(&self) -> (usize, Option<Instant>) {
        let backoff = self
            .meta("backoff")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(BACKOFF_SECS.len() - 1);
        let max_ms = (BACKOFF_SECS[BACKOFF_SECS.len() - 1] * 1000) as i64;
        let retry_at = self
            .meta("next_retry_at_ms")
            .and_then(|v| v.parse::<i64>().ok())
            .and_then(|target_ms| {
                let remaining_ms = target_ms - Utc::now().timestamp_millis();
                if remaining_ms <= 0 {
                    None
                } else {
                    Some(Instant::now() + Duration::from_millis(remaining_ms.min(max_ms) as u64))
                }
            });
        (backoff, retry_at)
    }

    fn save_backoff(&self, backoff: usize, delay_secs: u64) -> rusqlite::Result<()> {
        let next_ms = Utc::now().timestamp_millis() + (delay_secs as i64) * 1000;
        let tx = self.0.unchecked_transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO telemetry_meta VALUES ('backoff', ?1)",
            [backoff.to_string()],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO telemetry_meta VALUES ('next_retry_at_ms', ?1)",
            [next_ms.to_string()],
        )?;
        tx.commit()
    }

    fn clear_backoff(&self) -> rusqlite::Result<()> {
        self.0.execute(
            "DELETE FROM telemetry_meta WHERE key IN ('backoff','next_retry_at_ms')",
            [],
        )?;
        Ok(())
    }

    fn prune(&self) -> rusqlite::Result<()> {
        self.0.execute(
            "DELETE FROM pending_events WHERE created_ms <= ?1",
            [Utc::now().timestamp_millis() - TTL_MS],
        )?;
        self.0.execute("DELETE FROM pending_events WHERE rowid IN (SELECT rowid FROM pending_events ORDER BY created_ms DESC, rowid DESC LIMIT -1 OFFSET 500)", [])?;
        self.0.execute("DELETE FROM recent_preview WHERE id IN (SELECT id FROM recent_preview ORDER BY id DESC LIMIT -1 OFFSET 20)", [])?;
        Ok(())
    }

    #[cfg(test)]
    fn record(&self, pending: &Pending, enqueue: bool) -> anyhow::Result<()> {
        self.record_checked(pending, enqueue, || true)
    }

    fn record_checked(
        &self,
        pending: &Pending,
        enqueue: bool,
        authorized: impl FnOnce() -> bool,
    ) -> anyhow::Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        anyhow::ensure!(authorized(), "统计授权已变更");
        let now = Utc::now().timestamp_millis();
        if enqueue {
            tx.execute(
                "INSERT INTO pending_events VALUES (?1, ?2, ?3)",
                params![pending.event.event_id, serde_json::to_string(pending)?, now],
            )?;
        }
        tx.execute(
            "INSERT INTO recent_preview(payload, created_ms) VALUES (?1, ?2)",
            params![serde_json::to_string(&pending.event)?, now],
        )?;
        self.prune()?;
        tx.commit()?;
        Ok(())
    }

    fn refresh_preview(&self, shared: &Shared) {
        let rows = (|| -> rusqlite::Result<VecDeque<String>> {
            let mut stmt = self
                .0
                .prepare("SELECT payload FROM recent_preview ORDER BY id DESC LIMIT 20")?;
            let rows = stmt.query_map([], |row| row.get(0))?;
            rows.collect()
        })();
        let mut preview = shared.preview.lock().unwrap();
        if !shared.enabled.load(Ordering::Acquire) {
            preview.clear();
        } else if let Ok(rows) = rows {
            *preview = rows;
        }
        shared.preview_revision.fetch_add(1, Ordering::Release);
    }

    fn count(&self) -> usize {
        self.0
            .query_row("SELECT count(*) FROM pending_events", [], |row| row.get(0))
            .unwrap_or(0)
    }

    fn batch(&self) -> anyhow::Result<Option<(Vec<String>, Vec<u8>)>> {
        self.prune()?;
        let mut stmt = self.0.prepare(
            "SELECT event_id, payload FROM pending_events ORDER BY created_ms, rowid LIMIT 50",
        )?;
        let mut rows = stmt.query([])?;
        let mut context = None;
        let mut events = Vec::new();
        let mut body = Vec::new();
        let mut corrupt_ids = Vec::new();
        while let Some(row) = rows.next()? {
            let row_id: String = row.get(0)?;
            let raw_payload: String = row.get(1)?;
            let Ok(pending) = serde_json::from_str::<Pending>(&raw_payload) else {
                corrupt_ids.push(row_id);
                continue;
            };
            let batch_context = context.get_or_insert(pending.context.clone());
            if batch_context != &pending.context {
                break;
            }
            events.push(pending.event);
            let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
            serde_json::to_writer(
                &mut gzip,
                &Envelope {
                    schema_version: 1,
                    context: batch_context,
                    events: &events,
                },
            )?;
            gzip.flush()?;
            let candidate = gzip.finish()?;
            if candidate.len() > MAX_BODY {
                events.pop();
                if events.is_empty() {
                    corrupt_ids.push(row_id);
                }
                break;
            }
            body = candidate;
        }
        drop(rows);
        drop(stmt);
        if !corrupt_ids.is_empty() {
            let _ = self.delete(&corrupt_ids);
        }
        if events.is_empty() {
            return Ok(None);
        }
        Ok(Some((
            events.into_iter().map(|event| event.event_id).collect(),
            body,
        )))
    }

    fn delete(&self, ids: &[String]) -> rusqlite::Result<()> {
        let tx = self.0.unchecked_transaction()?;
        for id in ids {
            tx.execute("DELETE FROM pending_events WHERE event_id=?1", [id])?;
        }
        tx.commit()
    }
}

struct Worker {
    store: Store,
    disabled_marker: PathBuf,
    shared: Arc<Shared>,
    endpoint: Option<String>,
    http: Option<HttpSender>,
    install: Option<String>,
    session: String,
    backoff: usize,
    retry_at: Option<Instant>,
    last_flush: Instant,
}

impl Worker {
    // Different library roots can run concurrently but share one device identity.
    fn authorized(&self) -> bool {
        self.install.is_some()
            && matches!(self.disabled_marker.try_exists(), Ok(false))
            && self.store.meta("enabled").as_deref() == Some("1")
            && self.store.meta("install_id") == self.install
    }

    fn refresh_consent(&mut self) {
        if self.shared.enabled.load(Ordering::Acquire) && !self.authorized() {
            self.install = None;
            self.shared.enabled.store(false, Ordering::Release);
            self.shared.generation.fetch_add(1, Ordering::AcqRel);
            self.shared.preview.lock().unwrap().clear();
            self.shared.preview_revision.fetch_add(1, Ordering::Release);
        }
    }

    fn run(mut self, receiver: Receiver<Message>) {
        loop {
            match receiver.recv_timeout(Duration::from_secs(1)) {
                Ok(Message::Track(generation, event, ui_lang, dark)) => {
                    if self.shared.enabled.load(Ordering::Acquire)
                        && generation == self.shared.generation.load(Ordering::Acquire)
                        && let Some(install_id) = &self.install
                    {
                        let context = Context {
                            install_id: install_id.clone(),
                            session_id: self.session.clone(),
                            platform: if cfg!(windows) { "windows" } else { "macos" }.into(),
                            app_version: env!("CARGO_PKG_VERSION").into(),
                            ui_lang: if ui_lang == "es" { "es" } else { "zh" }.into(),
                            theme: if dark { "dark" } else { "light" }.into(),
                        };
                        let _ = self.store.record_checked(
                            &Pending { context, event },
                            self.endpoint.is_some(),
                            || self.authorized(),
                        );
                        self.store.refresh_preview(&self.shared);
                    }
                }
                Ok(Message::Enable(enabled, ack)) => {
                    let result = (|| -> anyhow::Result<()> {
                        if enabled {
                            let marker = &self.disabled_marker;
                            if marker.try_exists()? {
                                self.store.disable()?;
                            }
                            let tx = self.store.0.unchecked_transaction()?;
                            self.install = Some(self.store.install_id()?);
                            self.store.set_meta("enabled", "1")?;
                            tx.commit()?;
                            if marker.try_exists()? {
                                std::fs::remove_file(marker)?;
                            }
                        } else {
                            // Persist the opt-out independently of a locked queue database.
                            let marker = &self.disabled_marker;
                            let marker_result =
                                std::fs::File::create(marker).and_then(|file| file.sync_all());
                            let cleanup = self.store.disable();
                            self.install = None;
                            self.session = uuid();
                            if cleanup.is_err() {
                                marker_result?;
                                cleanup?;
                            }
                        }
                        Ok(())
                    })();
                    self.shared
                        .enabled
                        .store(enabled && result.is_ok(), Ordering::Release);
                    self.store.refresh_preview(&self.shared);
                    self.backoff = 0;
                    self.retry_at = None;
                    let _ = ack.send(result.is_ok());
                }
                Ok(Message::Reset(ack)) => {
                    if !self.authorized() {
                        let _ = ack.send(false);
                        continue;
                    }
                    let result = (|| -> rusqlite::Result<String> {
                        let tx = self.store.0.unchecked_transaction()?;
                        if !self.authorized() {
                            return Err(rusqlite::Error::QueryReturnedNoRows);
                        }
                        tx.execute_batch("DELETE FROM pending_events; DELETE FROM recent_preview; DELETE FROM telemetry_meta WHERE key='install_id';")?;
                        let install = self.store.install_id()?;
                        tx.commit()?;
                        Ok(install)
                    })();
                    let success = result.is_ok();
                    if let Ok(install) = result {
                        self.install = Some(install);
                        self.session = uuid();
                    }
                    self.shared
                        .enabled
                        .store(self.install.is_some(), Ordering::Release);
                    self.store.refresh_preview(&self.shared);
                    self.backoff = 0;
                    self.retry_at = None;
                    let _ = self.store.clear_backoff();
                    let _ = ack.send(success);
                }
                Ok(Message::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let deadline = Instant::now() + SHUTDOWN_FLUSH_TIMEOUT;
                    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
                        let count = self.store.count();
                        if count == 0 || self.retry_at.is_some_and(|t| t > Instant::now()) {
                            break;
                        }
                        self.flush(remaining, true);
                        if self.store.count() >= count {
                            break;
                        }
                    }
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            self.refresh_consent();
            let now = Instant::now();
            if self.shared.shutting_down.load(Ordering::Acquire) {
                continue;
            }
            let interval_elapsed = now.duration_since(self.last_flush) >= INTERVAL;
            if interval_elapsed {
                let _ = self.store.prune();
            }
            if self.endpoint.is_some()
                && self.shared.enabled.load(Ordering::Acquire)
                && (self.retry_at.is_some_and(|time| now >= time)
                    || (self.retry_at.is_none() && (interval_elapsed || self.store.count() >= 20)))
            {
                self.flush(Duration::from_secs(5), false);
            } else if interval_elapsed {
                self.last_flush = now;
            }
        }
    }

    fn flush(&mut self, timeout: Duration, shutting_down: bool) {
        self.refresh_consent();
        self.last_flush = Instant::now();
        let generation = self.shared.generation.load(Ordering::Acquire);
        if !self.shared.enabled.load(Ordering::Acquire)
            || self.retry_at.is_some_and(|t| t > Instant::now())
        {
            return;
        }
        let Some(endpoint) = &self.endpoint else {
            return;
        };
        let Some(http) = &self.http else {
            return;
        };
        let Ok(Some((ids, body))) = self.store.batch() else {
            self.retry_at = None;
            return;
        };
        if generation != self.shared.generation.load(Ordering::Acquire)
            || !self.shared.enabled.load(Ordering::Acquire)
        {
            return;
        }
        let cancelled = || {
            generation != self.shared.generation.load(Ordering::Acquire)
                || !self.shared.enabled.load(Ordering::Acquire)
                || !self.authorized()
                || (!shutting_down && self.shared.shutting_down.load(Ordering::Acquire))
        };
        let status = http.post(endpoint, body, timeout, cancelled);
        if status.is_none() && cancelled() {
            return;
        }
        self.apply_response(generation, &ids, status);
    }

    fn apply_response(&mut self, generation: u64, ids: &[String], status: Option<u16>) {
        if generation != self.shared.generation.load(Ordering::Acquire)
            || !self.shared.enabled.load(Ordering::Acquire)
        {
            return;
        }
        match status {
            Some(200 | 202 | 400 | 413 | 415 | 422) => {
                let _ = self.store.delete(ids);
                self.backoff = 0;
                self.retry_at = None;
                let _ = self.store.clear_backoff();
            }
            _ => {
                let max_idx = BACKOFF_SECS.len() - 1;
                let delay = BACKOFF_SECS[self.backoff.min(max_idx)];
                self.backoff = (self.backoff + 1).min(max_idx);
                self.retry_at = Some(Instant::now() + Duration::from_secs(delay));
                let _ = self.store.save_backoff(self.backoff, delay);
            }
        }
    }
}

struct HttpSender {
    runtime: tokio::runtime::Runtime,
    client: reqwest::Client,
}

impl HttpSender {
    fn new(endpoint: &str) -> Option<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        let client = crate::network::client_builder(endpoint)
            .connect_timeout(CONNECT_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .ok()?;
        Some(Self { runtime, client })
    }

    fn post(
        &self,
        endpoint: &str,
        body: Vec<u8>,
        timeout: Duration,
        cancelled: impl Fn() -> bool,
    ) -> Option<u16> {
        self.runtime.block_on(async {
            if cancelled() {
                return None;
            }
            let request = self
                .client
                .post(endpoint)
                .timeout(timeout)
                .header("Content-Type", "application/json")
                .header("Content-Encoding", "gzip")
                .body(body)
                .send();
            tokio::select! {
                response = request => Some(response.ok()?.status().as_u16()),
                _ = async {
                    while !cancelled() {
                        tokio::time::sleep(Duration::from_millis(25)).await;
                    }
                } => None,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::GzDecoder;
    use serde_json::json;
    use std::{
        io::{BufRead, BufReader, Read},
        net::TcpListener,
    };

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            Self(
                std::env::temp_dir()
                    .join(format!("clarora-telemetry-{}", uuid()))
                    .join("telemetry.sqlite"),
            )
        }
        fn client(&self, endpoint: Option<String>) -> Client {
            Client::start(Some(self.0.clone()), endpoint, false)
        }
        fn store(&self) -> Store {
            Store::open(self.0.clone()).unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    fn track(client: &Client) {
        client.track(
            Name::UiAction,
            "listening",
            json!({"action":"audio.blind_mode"}),
            "es",
            true,
        );
    }

    fn wait_for(mut condition: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !condition() {
            assert!(Instant::now() < deadline, "condition timed out");
            thread::sleep(Duration::from_millis(10));
        }
    }

    type Mock = (String, Receiver<(String, Value, usize)>, JoinHandle<()>);

    fn mock(status: u16) -> Mock {
        mock_with_gate(status, None)
    }

    fn mock_with_gate(status: u16, gate: Option<Receiver<()>>) -> Mock {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!(
            "http://{}/v1/telemetry/events",
            listener.local_addr().unwrap()
        );
        let (tx, rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline, "no HTTP request");
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => panic!("{e}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut headers = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                headers.push_str(&line);
            }
            let length = headers
                .lines()
                .find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    key.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().unwrap())
                })
                .unwrap();
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let mut raw = String::new();
            GzDecoder::new(body.as_slice())
                .read_to_string(&mut raw)
                .unwrap();
            let value = serde_json::from_str(&raw).unwrap();
            tx.send((headers, value, length)).unwrap();
            if let Some(gate) = gate {
                gate.recv_timeout(Duration::from_secs(10)).unwrap();
            }
            // The client may cancel an in-flight request on opt-out.
            let _ = write!(
                stream,
                "HTTP/1.1 {status} Test\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
        });
        (endpoint, rx, worker)
    }

    #[test]
    fn default_and_local_preview() {
        let fixture = Fixture::new();
        let mut client = fixture.client(None);
        assert!(!client.enabled());
        track(&client);
        assert!(client.recent_json_preview(10).is_empty());
        assert_eq!(fixture.store().meta("enabled").as_deref(), Some("0"));
        assert!(fixture.store().meta("install_id").is_none());
        assert_eq!(fixture.store().count(), 0);
        assert!(client.set_enabled(true));
        for _ in 0..25 {
            track(&client);
        }
        wait_for(|| client.recent_json_preview(100).len() == 20);
        assert_eq!(fixture.store().count(), 0);
        assert_eq!(client.recent_json_preview(10).len(), 10);
        client.shutdown();
    }

    #[test]
    fn disable_clears_and_reenable_rotates() {
        let fixture = Fixture::new();
        let mut client = fixture.client(Some("http://127.0.0.1:1".into()));
        assert!(client.set_enabled(true));
        let old_id = fixture.store().meta("install_id").unwrap();
        track(&client);
        wait_for(|| client.recent_json_preview(10).len() == 1);
        assert_eq!(fixture.store().count(), 1);
        assert!(client.set_enabled(false));
        track(&client);
        assert!(!client.enabled());
        assert_eq!(fixture.store().count(), 0);
        assert!(client.recent_json_preview(10).is_empty());
        assert!(fixture.store().meta("install_id").is_none());
        let previews: usize = fixture
            .store()
            .0
            .query_row("SELECT count(*) FROM recent_preview", [], |r| r.get(0))
            .unwrap();
        assert_eq!(previews, 0);
        assert!(client.set_enabled(true));
        let new_id = fixture.store().meta("install_id").unwrap();
        assert_ne!(old_id, new_id);
        track(&client);
        wait_for(|| client.recent_json_preview(10).len() == 1);
        let (_, body) = fixture.store().batch().unwrap().unwrap();
        let before_reset: Value = serde_json::from_reader(GzDecoder::new(body.as_slice())).unwrap();
        assert!(client.reset_install_id());
        assert_ne!(new_id, fixture.store().meta("install_id").unwrap());
        assert!(client.recent_json_preview(10).is_empty());
        track(&client);
        wait_for(|| client.recent_json_preview(10).len() == 1);
        let (_, body) = fixture.store().batch().unwrap().unwrap();
        let after_reset: Value = serde_json::from_reader(GzDecoder::new(body.as_slice())).unwrap();
        assert_ne!(before_reset["session_id"], after_reset["session_id"]);
        assert_eq!(fixture.store().count(), 1);
        assert!(client.set_enabled(false));
        client.shutdown();
    }

    #[test]
    fn another_library_cannot_keep_using_revoked_identity() {
        for reset in [false, true] {
            let fixture = Fixture::new();
            let first = fixture.client(None);
            assert!(first.set_enabled(true));
            let mut other = fixture.client(Some("http://127.0.0.1:1".into()));
            assert!(other.enabled());
            assert!(if reset {
                first.reset_install_id()
            } else {
                first.set_enabled(false)
            });
            track(&other);
            other.shutdown();
            assert!(!other.enabled());
            assert_eq!(fixture.store().count(), 0);
        }
    }

    #[test]
    fn shutdown_waits_for_opt_out_when_queue_is_full() {
        let fixture = Fixture::new();
        let mut client = fixture.client(None);
        assert!(client.set_enabled(true));
        let blocker = fixture.store();
        blocker.0.execute_batch("BEGIN IMMEDIATE").unwrap();
        track(&client);
        thread::sleep(Duration::from_millis(50));
        for _ in 0..260 {
            track(&client);
        }
        let shared = client.shared.clone();
        let unlock = thread::spawn(move || {
            wait_for(|| shared.shutting_down.load(Ordering::Acquire));
            thread::sleep(Duration::from_millis(30));
            blocker.0.execute_batch("ROLLBACK").unwrap();
        });
        let ack = client.request_change(Some(false)).unwrap();
        assert!(client.pending_send.lock().unwrap().is_some());
        client.shutdown();
        unlock.join().unwrap();
        let restarted = fixture.client(None);
        assert_eq!(ack.recv(), Ok(true));
        assert!(!restarted.enabled());
    }
    #[test]
    fn opt_out_survives_locked_queue_and_restart() {
        let fixture = Fixture::new();
        let mut client = fixture.client(None);
        assert!(client.set_enabled(true));
        let old_id = fixture.store().meta("install_id").unwrap();
        let blocker = fixture.store();
        blocker.0.execute_batch("BEGIN IMMEDIATE").unwrap();

        let start = Instant::now();
        let completion = client.request_change(Some(false)).unwrap();
        assert!(start.elapsed() < Duration::from_secs(1));
        assert!(!client.enabled());
        assert!(!completion.recv_timeout(Duration::from_secs(10)).unwrap());
        assert_eq!(blocker.meta("enabled").as_deref(), Some("1"));

        blocker.0.execute_batch("ROLLBACK").unwrap();
        client.shutdown();
        let restarted = fixture.client(None);
        assert!(!restarted.enabled());
        assert!(restarted.set_enabled(true));
        assert_ne!(fixture.store().meta("install_id").unwrap(), old_id);
    }

    #[test]
    fn overrides_saved_opt_in() {
        assert!(override_disabled(Some("1"), None));
        assert!(override_disabled(None, Some("1")));
        assert!(!override_disabled(Some("0"), Some("true")));
        let fixture = Fixture::new();
        {
            let client = fixture.client(None);
            assert!(client.set_enabled(true));
        }
        let client = Client::start(Some(fixture.0.clone()), None, true);
        assert!(client.forced_off());
        assert!(!client.enabled());
        assert!(!client.set_enabled(true));
        track(&client);
        assert!(fixture.store().meta("install_id").is_none());
        assert!(client.recent_json_preview(10).is_empty());
    }

    #[test]
    fn viewport_boundaries() {
        for (width, bucket) in [
            (0., "lt_1024"),
            (1023.9, "lt_1024"),
            (1024., "1024_1279"),
            (1279.9, "1024_1279"),
            (1280., "1280_1439"),
            (1439.9, "1280_1439"),
            (1440., "1440_1799"),
            (1799.9, "1440_1799"),
            (1800., "gte_1800"),
            (5000., "gte_1800"),
        ] {
            assert_eq!(viewport_bucket(width), bucket);
        }
    }

    #[test]
    fn wire_privacy_and_shape() {
        let fixture = Fixture::new();
        let client = fixture.client(Some("http://127.0.0.1:1".into()));
        assert!(client.set_enabled(true));
        client.track(
            Name::UiAction,
            "listening",
            json!({"action":"private title"}),
            "es",
            true,
        );
        client.track(
            Name::UiAction,
            "private_title",
            json!({"action":"audio.blind_mode"}),
            "es",
            true,
        );
        client.track(
            Name::UiAction,
            "listening",
            json!({"action":{"nested":{"path":"secret"}}}),
            "es",
            true,
        );
        client.track(
            Name::UiAction,
            "listening",
            json!({"action":"x".repeat(2049)}),
            "es",
            true,
        );
        track(&client);
        wait_for(|| client.recent_json_preview(10).len() == 1);
        let (_, body) = fixture.store().batch().unwrap().unwrap();
        let mut raw = String::new();
        GzDecoder::new(body.as_slice())
            .read_to_string(&mut raw)
            .unwrap();
        let envelope: Value = serde_json::from_str(&raw).unwrap();
        assert!(body.len() <= MAX_BODY);
        let keys = |object: &Value| {
            object
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<std::collections::BTreeSet<_>>()
        };
        let expected = |names: &[&str]| {
            names
                .iter()
                .map(|name| name.to_string())
                .collect::<std::collections::BTreeSet<_>>()
        };
        assert_eq!(
            keys(&envelope),
            expected(&[
                "schema_version",
                "install_id",
                "session_id",
                "platform",
                "app_version",
                "ui_lang",
                "theme",
                "events"
            ])
        );
        assert_eq!(envelope["schema_version"], 1);
        assert_eq!(envelope["app_version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(envelope["ui_lang"], "es");
        assert_eq!(envelope["theme"], "dark");
        assert!(matches!(
            envelope["platform"].as_str(),
            Some("macos" | "windows")
        ));
        for key in ["install_id", "session_id"] {
            assert_eq!(
                Uuid::parse_str(envelope[key].as_str().unwrap())
                    .unwrap()
                    .get_version_num(),
                4
            );
        }
        let events = envelope["events"].as_array().unwrap();
        assert_eq!(events.len(), 1);
        let event = &events[0];
        assert_eq!(
            keys(event),
            expected(&["event_id", "name", "screen", "occurred_at", "props"])
        );
        assert_eq!(
            Uuid::parse_str(event["event_id"].as_str().unwrap())
                .unwrap()
                .get_version_num(),
            4
        );
        assert_eq!(event["name"], "ui_action");
        assert_eq!(event["screen"], "listening");
        let timestamp = event["occurred_at"].as_str().unwrap();
        assert!(timestamp.ends_with('Z'));
        assert!(chrono::DateTime::parse_from_rfc3339(timestamp).is_ok());
        assert!(valid_props(&event["props"]));
        assert!(event["props"].to_string().len() <= 2048);
        assert!(
            event["props"]
                .as_object()
                .unwrap()
                .values()
                .all(|v| !v.is_object() && !v.is_array() && !v.is_null())
        );
        assert_eq!(fixture.store().count(), 1);
        assert_eq!(
            serde_json::from_str::<Value>(&client.recent_json_preview(1)[0]).unwrap(),
            *event
        );
        assert!(client.set_enabled(false));
    }

    #[test]
    fn shutdown_flush_posts_gzip() {
        let fixture = Fixture::new();
        let (endpoint, rx, server) = mock(202);
        let mut client = fixture.client(Some(endpoint));
        assert!(client.set_enabled(true));
        track(&client);
        client.shutdown();
        let (headers, envelope, length) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        server.join().unwrap();
        assert!(headers.starts_with("POST /v1/telemetry/events HTTP/1.1"));
        assert!(
            headers
                .to_ascii_lowercase()
                .contains("content-type: application/json")
        );
        assert!(
            headers
                .to_ascii_lowercase()
                .contains("content-encoding: gzip")
        );
        assert!(length <= MAX_BODY);
        assert_eq!(envelope["events"].as_array().unwrap().len(), 1);
        assert_eq!(fixture.store().count(), 0);
    }

    #[test]
    fn disable_during_http_preserves_reenabled_queue() {
        let fixture = Fixture::new();
        let (release, gate) = mpsc::channel();
        let (endpoint, rx, server) = mock_with_gate(202, Some(gate));
        let client = fixture.client(Some(endpoint));
        assert!(client.set_enabled(true));
        for _ in 0..20 {
            track(&client);
        }
        let (_, old_envelope, _) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(client.set_enabled(false));
        assert!(client.set_enabled(true));
        track(&client);
        wait_for(|| client.recent_json_preview(10).len() == 1);
        release.send(()).unwrap();
        server.join().unwrap();
        let (_, body) = fixture.store().batch().unwrap().unwrap();
        let new_envelope: Value = serde_json::from_reader(GzDecoder::new(body.as_slice())).unwrap();
        assert_ne!(old_envelope["install_id"], new_envelope["install_id"]);
        assert_ne!(old_envelope["session_id"], new_envelope["session_id"]);
        assert_eq!(new_envelope["events"].as_array().unwrap().len(), 1);
        assert_eq!(fixture.store().count(), 1);
        assert!(client.set_enabled(false));
    }

    #[test]
    fn http_statuses_and_threshold() {
        for status in [200, 202, 400, 413, 415, 422, 429, 500] {
            let fixture = Fixture::new();
            let (endpoint, rx, server) = mock(status);
            let mut client = fixture.client(Some(endpoint));
            assert!(client.set_enabled(true));
            for _ in 0..20 {
                track(&client);
            }
            let (_, envelope, _) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
            assert_eq!(envelope["events"].as_array().unwrap().len(), 20);
            server.join().unwrap();
            let expected = if matches!(status, 200 | 202 | 400 | 413 | 415 | 422) {
                0
            } else {
                20
            };
            wait_for(|| fixture.store().count() == expected);
            client.shutdown();
            assert_eq!(fixture.store().count(), expected);
        }
    }

    #[test]
    fn response_backoff_and_stale_generation() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let shared = Arc::new(Shared {
            enabled: AtomicBool::new(true),
            generation: AtomicU64::new(1),
            shutting_down: AtomicBool::new(false),
            preview_revision: AtomicU64::new(0),
            preview: Mutex::new(VecDeque::new()),
        });
        let context = Context {
            install_id: uuid(),
            session_id: uuid(),
            platform: "macos".into(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            ui_lang: "zh".into(),
            theme: "light".into(),
        };
        let id = uuid();
        let event = Event {
            event_id: id.clone(),
            name: Name::UiAction,
            screen: "listening".into(),
            occurred_at: Utc::now().to_rfc3339(),
            props: json!({"action": "audio.blind_mode"}),
        };
        store.record(&Pending { context, event }, true).unwrap();
        let mut worker = Worker {
            disabled_marker: fixture.0.with_extension("disabled"),
            store,
            shared,
            endpoint: None,
            http: None,
            install: None,
            session: uuid(),
            backoff: 0,
            retry_at: None,
            last_flush: Instant::now(),
        };
        let ids = [id];
        for (status, delay) in [
            (Some(429), 30),
            (Some(500), 120),
            (None, 600),
            (Some(503), 3600),
            (None, 21600),
            (Some(404), 21600),
        ] {
            let before = Instant::now();
            worker.apply_response(1, &ids, status);
            assert_eq!(worker.store.count(), 1);
            let retry = worker.retry_at.unwrap();
            assert!(retry >= before + Duration::from_secs(delay));
            assert!(retry <= Instant::now() + Duration::from_secs(delay));
        }
        let (persisted_backoff, persisted_retry) = fixture.store().load_backoff();
        assert_eq!(persisted_backoff, 4);
        assert!(persisted_retry.is_some());
        worker.shared.generation.store(2, Ordering::Release);
        worker.apply_response(1, &ids, Some(202));
        assert_eq!(worker.store.count(), 1);
        assert_eq!(worker.backoff, 4);
        worker.apply_response(2, &ids, Some(400));
        assert_eq!(worker.store.count(), 0);
        assert_eq!(worker.backoff, 0);
        assert!(worker.retry_at.is_none());
        let (cleared_backoff, cleared_retry) = fixture.store().load_backoff();
        assert_eq!(cleared_backoff, 0);
        assert!(cleared_retry.is_none());
    }

    #[test]
    fn queue_cap_and_ttl() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let context = Context {
            install_id: uuid(),
            session_id: uuid(),
            platform: "macos".into(),
            app_version: "1".into(),
            ui_lang: "zh".into(),
            theme: "light".into(),
        };
        let mut ids = Vec::new();
        for _ in 0..505 {
            let event = Event {
                event_id: uuid(),
                name: Name::UiAction,
                screen: "video".into(),
                occurred_at: Utc::now().to_rfc3339(),
                props: json!({"action":"video.sub_toggle"}),
            };
            ids.push(event.event_id.clone());
            store
                .record(
                    &Pending {
                        context: context.clone(),
                        event,
                    },
                    true,
                )
                .unwrap();
        }
        assert_eq!(store.count(), 500);
        let oldest: String = store
            .0
            .query_row(
                "SELECT event_id FROM pending_events ORDER BY created_ms, rowid LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(oldest, ids[5]);
        store
            .0
            .execute(
                "UPDATE pending_events SET created_ms=?1 WHERE event_id=?2",
                params![Utc::now().timestamp_millis() - TTL_MS - 1, ids[5]],
            )
            .unwrap();
        store.prune().unwrap();
        assert_eq!(store.count(), 499);
        let (batch, body) = store.batch().unwrap().unwrap();
        assert_eq!(batch.len(), 50);
        assert!(body.len() <= MAX_BODY);
    }

    #[test]
    fn corrupt_pending_row_is_evicted_without_stalling_batch() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let now = Utc::now().timestamp_millis();
        store
            .0
            .execute(
                "INSERT INTO pending_events VALUES ('corrupt-id', '{not-json', ?1)",
                params![now - 10],
            )
            .unwrap();
        let valid_id = uuid();
        let pending = Pending {
            context: Context {
                install_id: uuid(),
                session_id: uuid(),
                platform: "macos".into(),
                app_version: "0.6.0".into(),
                ui_lang: "zh".into(),
                theme: "dark".into(),
            },
            event: Event {
                event_id: valid_id.clone(),
                name: Name::PageEnter,
                screen: "listening".into(),
                occurred_at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                props: json!({}),
            },
        };
        store.record(&pending, true).unwrap();
        let (batch, _) = store.batch().unwrap().unwrap();
        assert_eq!(batch, vec![valid_id]);
        assert_eq!(store.count(), 1);
    }
}
