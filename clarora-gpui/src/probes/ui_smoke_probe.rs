//! Hidden-window Windows UI smoke: real GPUI window, AppView navigation and assistant.
//! This intentionally avoids macOS-only native pointer events; it is a startup and
//! handler smoke, not mouse/keyboard/visual acceptance.
use crate::*;
use clarora_gpui::assistant::{Reference, ReferenceKind};
use clarora_gpui::learning_skill_occurrences::{OccurrenceKind, OccurrenceTarget};
use std::collections::HashMap;
use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex, OnceLock};

const OCC_SKILL_TITLE: &str = "Occurrences smoke skill";

struct IterationMock {
    host: String,
    address: String,
    stop: Arc<std::sync::atomic::AtomicBool>,
    seen: Arc<Mutex<Vec<String>>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl IterationMock {
    fn start(responses: Vec<String>) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?.to_string();
        let host = format!("http://{address}");
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (end, records) = (stop.clone(), seen.clone());
        let worker = std::thread::spawn(move || {
            use std::sync::atomic::Ordering;
            for response in responses {
                let deadline = Instant::now() + Duration::from_secs(25);
                let (mut stream, _) = loop {
                    if end.load(Ordering::SeqCst) {
                        return;
                    }
                    match listener.accept() {
                        Ok(pair) => break pair,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            if Instant::now() >= deadline {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => return,
                    }
                };
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
                let mut input = Vec::new();
                let mut block = [0u8; 16384];
                let split = loop {
                    let count = match stream.read(&mut block) {
                        Ok(0) | Err(_) => return,
                        Ok(count) => count,
                    };
                    input.extend_from_slice(&block[..count]);
                    if input.len() > 4 * 1024 * 1024 {
                        return;
                    }
                    if let Some(index) = input.windows(4).position(|part| part == b"\r\n\r\n") {
                        break index + 4;
                    }
                };
                let headers = String::from_utf8_lossy(&input[..split]).into_owned();
                let length = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                while input.len() < split + length {
                    let count = match stream.read(&mut block) {
                        Ok(0) | Err(_) => return,
                        Ok(count) => count,
                    };
                    input.extend_from_slice(&block[..count]);
                }
                records
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&input[split..split + length]).into_owned());
                let body = json!({
                    "choices": [{
                        "message": {"content": response},
                        "finish_reason": "stop"
                    }]
                })
                .to_string();
                if write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .is_err()
                {
                    return;
                }
                let _ = stream.flush();
            }
        });
        Ok(Self {
            host,
            address,
            stop,
            seen,
            worker: Some(worker),
        })
    }

    fn finish(mut self) -> Result<usize> {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(&self.address);
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| anyhow::anyhow!("iteration UI mock worker panicked"))?;
        }
        Ok(self.seen.lock().unwrap().len())
    }
}

impl Drop for IterationMock {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(&self.address);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
const OCC_AUDIO_ID: &str = "skill-occ-audio";
const OCC_PRACTICE_ID: &str = "skill-occ-practice";
const OCC_LOCATE_START: f64 = 1.2;

const PAGES: &[&str] = &[
    "flashcard",
    "listening",
    "video",
    "pdf",
    "settings",
    "stats",
];

static CAPTION_BOUNDS: OnceLock<Mutex<Option<Bounds<Pixels>>>> = OnceLock::new();
static CALENDAR_BOUNDS: OnceLock<Mutex<HashMap<String, Bounds<Pixels>>>> = OnceLock::new();

fn caption_bounds_cell() -> &'static Mutex<Option<Bounds<Pixels>>> {
    CAPTION_BOUNDS.get_or_init(Default::default)
}

fn calendar_bounds_cell() -> &'static Mutex<HashMap<String, Bounds<Pixels>>> {
    CALENDAR_BOUNDS.get_or_init(Default::default)
}

pub(crate) fn reset_calendar_probe_bounds() {
    calendar_bounds_cell().lock().unwrap().clear();
}

pub(crate) fn calendar_probe_bounds(key: &str) -> Option<Bounds<Pixels>> {
    calendar_bounds_cell().lock().unwrap().get(key).copied()
}

pub(crate) fn calendar_probe_keys() -> Vec<String> {
    let mut keys = calendar_bounds_cell()
        .lock()
        .unwrap()
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    keys.sort();
    keys
}

/// Debug-only layout probe for focus-calendar elements. It records actual
/// painted bounds in the hidden-window UI smoke so pointer input can be
/// dispatched relative to the rendered calendar rather than fixed offsets.
pub(crate) fn calendar_probe_marker(key: &str) -> Option<AnyElement> {
    if !std::env::args().any(|arg| arg == "--ui-smoke-check") {
        return None;
    }
    let key = key.to_owned();
    Some(
        canvas(
            |_, _, _| (),
            move |bounds, _, _, _| {
                calendar_bounds_cell()
                    .lock()
                    .unwrap()
                    .insert(key.clone(), bounds);
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element(),
    )
}

pub(crate) fn reset_caption_probe() {
    *caption_bounds_cell().lock().unwrap() = None;
}

pub(crate) fn caption_probe_bounds() -> Option<Bounds<Pixels>> {
    *caption_bounds_cell().lock().unwrap()
}

/// Debug-only layout probe for the `card-video-caption` element. It is only
/// mounted when the hidden-window smoke probe is active.
pub(crate) fn caption_probe() -> Option<AnyElement> {
    if !std::env::args().any(|arg| arg == "--ui-smoke-check") {
        return None;
    }
    Some(
        canvas(
            |_, _, _| (),
            |bounds, _, _, _| {
                *caption_bounds_cell().lock().unwrap() = Some(bounds);
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element(),
    )
}

struct ProbeYesterdayFixture {
    date: String,
    long_start: u64,
    long_end: u64,
    short_a_start: u64,
    short_a_end: u64,
    short_b_start: u64,
    short_b_end: u64,
}

fn probe_yesterday_fixture() -> Option<ProbeYesterdayFixture> {
    let date = (clarora_gpui::data::current_study_date() - chrono::Duration::days(1))
        .format("%Y-%m-%d")
        .to_string();
    let (day_start, _) = clarora_gpui::focus_periods::day_bounds(&date)?;
    let long_start = day_start + 4 * 3_600_000;
    let long_end = long_start + 2 * 3_600_000 + 1_800_000;
    let short_a_start = day_start + 7 * 3_600_000;
    let short_a_end = short_a_start + 25_000;
    let short_b_start = short_a_end + 2_000;
    let short_b_end = short_b_start + 23_000;
    Some(ProbeYesterdayFixture {
        date,
        long_start,
        long_end,
        short_a_start,
        short_a_end,
        short_b_start,
        short_b_end,
    })
}

fn probe_legacy_only_end() -> Option<u64> {
    let date = (clarora_gpui::data::current_study_date() - chrono::Duration::days(2))
        .format("%Y-%m-%d")
        .to_string();
    let (day_start, _) = clarora_gpui::focus_periods::day_bounds(&date)?;
    Some(day_start + 8 * 3_600_000 + 600_000)
}

fn probe_calendar_bounds(key: &str) -> Result<Bounds<Pixels>> {
    calendar_probe_bounds(key).with_context(|| format!("calendar probe bounds missing: {key}"))
}

fn probe_mouse_click(window: &mut Window, cx: &mut App, position: Point<Pixels>) {
    window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }),
        cx,
    );
    window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
        }),
        cx,
    );
}

#[cfg(target_os = "macos")]
fn probe_mouse_right_click(window: &mut Window, cx: &mut App, position: Point<Pixels>) {
    window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Right,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }),
        cx,
    );
    window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Right,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
        }),
        cx,
    );
}

#[cfg(target_os = "macos")]
mod preview_pasteboard {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypePNG};
    use objc2_foundation::{NSData, NSString};

    pub(super) type Snapshot = Vec<(String, Vec<u8>)>;

    pub(super) fn snapshot() -> Snapshot {
        let board = NSPasteboard::generalPasteboard();
        let Some(types) = board.types() else {
            return Vec::new();
        };
        (0..types.count())
            .filter_map(|index| {
                let kind = types.objectAtIndex(index);
                let data = board.dataForType(&kind)?;
                Some((kind.to_string(), data.to_vec()))
            })
            .collect()
    }

    pub(super) fn png() -> Option<Vec<u8>> {
        let board = NSPasteboard::generalPasteboard();
        board
            .dataForType(unsafe { NSPasteboardTypePNG })
            .map(|data| data.to_vec())
    }

    pub(super) struct Restore(pub(super) Snapshot);
    impl Drop for Restore {
        fn drop(&mut self) {
            let board = NSPasteboard::generalPasteboard();
            board.clearContents();
            for (kind, bytes) in &self.0 {
                let data =
                    unsafe { NSData::dataWithBytes_length(bytes.as_ptr().cast(), bytes.len()) };
                let kind = NSString::from_str(kind);
                board.setData_forType(Some(&data), &kind);
            }
        }
    }
}

fn probe_mouse_scroll(
    window: &mut Window,
    cx: &mut App,
    position: Point<Pixels>,
    delta: Point<Pixels>,
) {
    window.dispatch_event(
        PlatformInput::Scroll(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(delta),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        }),
        cx,
    );
}

fn probe_dst_mode() -> Option<String> {
    std::env::var("CLARORA_UI_SMOKE_DST")
        .ok()
        .filter(|mode| matches!(mode.as_str(), "spring" | "fall"))
}

fn prepared_focus_note_image(rgb: [u8; 4]) -> Result<focus_notes::PreparedImage> {
    let image = image::RgbaImage::from_pixel(8, 8, image::Rgba(rgb));
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png)?;
    focus_notes::PreparedImage::from_bytes(png.into_inner())
}

pub(crate) fn prepare(out: &Path) -> Result<Library> {
    fs::create_dir_all(out)?;
    let lib = Library::open(out.join("library"))?;
    lib.put(
        "sentence_cards",
        json!({
            "id": "ui-smoke-card",
            "text": "A short smoke-test sentence.",
            "translation": "一句冒烟测试文本。",
            "notes": ""
        }),
    )?;
    clarora_gpui::annotations::save(
        &lib,
        &clarora_gpui::annotations::Annotation {
            id: "ui-smoke-annotation".into(),
            target_kind: clarora_gpui::annotations::AUDIO.into(),
            target_id: "ui-smoke-audio".into(),
            start: 1.,
            end: 2.,
            quote: "skillhubannotation".into(),
            cue_text: "UI smoke annotation cue.".into(),
            note: "UI smoke annotation note.".into(),
            created_at: "2026-12-01 00:00:00".into(),
            updated_at: "2026-12-01 00:00:00".into(),
        },
    )?;
    clarora_gpui::annotations::save_card_note(
        &lib,
        "sentence",
        "ui-smoke-card",
        "UI smoke card note skillhubcardnote",
    )?;
    clarora_gpui::learning_skills::SkillBook::default().upsert(
        &lib.root,
        &clarora_gpui::learning_skills::Skill {
            id: String::new(),
            title: "UI smoke skill".into(),
            summary: "UI smoke skill summary smokeskillonly".into(),
            examples: vec!["A smoke phrase example.".into()],
            patterns: vec!["smoke phrase".into()],
            sources: vec!["UI smoke source".into()],
            enabled: true,
        },
    )?;
    let video_clip_path = lib.root.join("media").join("ui-smoke-clip.mp4");
    fs::create_dir_all(lib.root.join("media"))?;
    fs::write(&video_clip_path, b"video-clip-smoke-fixture")?;
    lib.db()?.execute(
        "INSERT INTO video_clips(id, en_text, zh_text, video_uri, created_at) VALUES('ui-smoke-video-card', 'Flooring includes tile, wood and carpet.', '地板材料包括瓷砖、木材和地毯。', ?, '2026-12-15 00:00:00')",
        rusqlite::params![video_clip_path.to_string_lossy()],
    )?;
    lib.set_setting("last_page", "flashcard")?;
    let plan = clarora_gpui::study_plan::build_offline_plan(
        &lib,
        &clarora_gpui::study_plan::PlanGoal::default(),
    )?;
    clarora_gpui::study_plan::store::save_plan(&lib, &plan)?;
    let now = clarora_gpui::focus_timer::now_ms() as i64;
    let today_label = clarora_gpui::data::current_study_date()
        .format("%Y-%m-%d")
        .to_string();
    let today_start = clarora_gpui::focus_periods::day_bounds(&today_label)
        .map(|(start, _)| start)
        .unwrap_or(0);
    let mut db = lib.db()?;
    let tx = db.transaction()?;
    if now as u64 >= today_start.saturating_add(30 * 60_000) {
        tx.execute(
            "INSERT INTO focus_sessions(id,ended_ms,goal_ms,actual_ms,distractions,review_pending) VALUES('ui-smoke-round',?,?,?,0,0)",
            rusqlite::params![now - 10 * 60_000, 25 * 60_000, 20 * 60_000],
        )?;
        tx.execute(
            "INSERT INTO focus_segments(id,round_id,kind,started_ms,ended_ms,checkpoint_ms) VALUES('ui-smoke-focus','ui-smoke-round','focus',?,?,?)",
            rusqlite::params![now - 30 * 60_000, now - 10 * 60_000, now - 10 * 60_000],
        )?;
        tx.execute(
            "INSERT INTO focus_segments(id,round_id,kind,started_ms,ended_ms,checkpoint_ms) VALUES('ui-smoke-pause','ui-smoke-round','pause',?,?,?)",
            rusqlite::params![now - 20 * 60_000, now - 15 * 60_000, now - 15 * 60_000],
        )?;
        tx.execute(
            "INSERT INTO focus_sessions(id,ended_ms,goal_ms,actual_ms,distractions,review_pending) VALUES('ui-smoke-legacy-round',?,?,?,0,0)",
            rusqlite::params![now - 60 * 60_000, 25 * 60_000, 12 * 60_000],
        )?;
    }
    if let Some(fixture) = probe_yesterday_fixture() {
        for (round_id, ended_ms, started_ms) in [
            (
                "ui-smoke-yesterday-long",
                fixture.long_end,
                fixture.long_start,
            ),
            (
                "ui-smoke-yesterday-short-a",
                fixture.short_a_end,
                fixture.short_a_start,
            ),
            (
                "ui-smoke-yesterday-short-b",
                fixture.short_b_end,
                fixture.short_b_start,
            ),
        ] {
            tx.execute(
                "INSERT INTO focus_sessions(id,ended_ms,goal_ms,actual_ms,distractions,review_pending) VALUES(?,?,?,?,0,0)",
                rusqlite::params![round_id, ended_ms as i64, 0i64, (ended_ms - started_ms) as i64],
            )?;
            tx.execute(
                "INSERT INTO focus_segments(id,round_id,kind,started_ms,ended_ms,checkpoint_ms) VALUES(?,?,'focus',?,?,?)",
                rusqlite::params![
                    format!("{round_id}-focus"),
                    round_id,
                    started_ms as i64,
                    ended_ms as i64,
                    ended_ms as i64
                ],
            )?;
        }
    }
    if let Some(legacy_end) = probe_legacy_only_end() {
        tx.execute(
            "INSERT INTO focus_sessions(id,ended_ms,goal_ms,actual_ms,distractions,review_pending) VALUES('ui-smoke-legacy-only',?,?,?,0,0)",
            rusqlite::params![legacy_end as i64, 0i64, 15 * 60_000i64],
        )?;
    }
    if let Some(mode) = probe_dst_mode() {
        let segments: Vec<(&str, &str, &str)> = match mode.as_str() {
            "fall" => vec![
                (
                    "ui-smoke-dst-first",
                    "2026-11-01T05:10:00Z",
                    "2026-11-01T05:30:00Z",
                ),
                (
                    "ui-smoke-dst-second",
                    "2026-11-01T06:10:00Z",
                    "2026-11-01T06:30:00Z",
                ),
            ],
            "spring" => vec![(
                "ui-smoke-dst-spring",
                "2026-03-08T06:30:00Z",
                "2026-03-08T07:30:00Z",
            )],
            _ => Vec::new(),
        };
        for (round_id, start, end) in segments {
            let start = chrono::DateTime::parse_from_rfc3339(start)?.timestamp_millis() as u64;
            let end = chrono::DateTime::parse_from_rfc3339(end)?.timestamp_millis() as u64;
            tx.execute(
                "INSERT INTO focus_sessions(id,ended_ms,goal_ms,actual_ms,distractions,review_pending) VALUES(?,?,?,?,0,0)",
                rusqlite::params![round_id, end as i64, 0i64, (end - start) as i64],
            )?;
            tx.execute(
                "INSERT INTO focus_segments(id,round_id,kind,started_ms,ended_ms,checkpoint_ms) VALUES(?,?,'focus',?,?,?)",
                rusqlite::params![
                    format!("{round_id}-focus"),
                    round_id,
                    start as i64,
                    end as i64,
                    end as i64
                ],
            )?;
        }
    }
    tx.commit()?;
    // A note with an image so the preview command path is exercised with a real
    // library-relative media file.
    let image = {
        let image = image::RgbaImage::from_pixel(8, 8, image::Rgba([40, 120, 200, 255]));
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png)?;
        focus_notes::PreparedImage::from_bytes(png.into_inner())?
    };
    focus_notes::save_with_images(&lib, "UI smoke 图片想法", &[image], now as u64)?;
    Ok(lib)
}

pub(crate) struct Probe {
    out: PathBuf,
    started: Instant,
    stage: usize,
    cases: Vec<Value>,
    page_index: usize,
    viewport: Option<(f32, f32)>,
    reader_scroll_retries: usize,
    zh_fallback_back: Option<(usize, String)>,
    settings_draw_step: usize,
    settings_draw_wait: bool,
    settings_draw_restore: Option<(bool, bool, f32)>,
    stats_probe_retries: usize,
    plan_stats_revision: Option<u64>,
    skill_occ_id: Option<String>,
    skill_occ_locate_index: Option<usize>,
    iteration_mock: Option<IterationMock>,
    iteration_ids: Vec<String>,
    iteration_target_id: Option<String>,
    calendar_axis_anchor: Option<Bounds<Pixels>>,
    calendar_grid_anchor: Option<Bounds<Pixels>>,
    calendar_date_anchor: Option<Bounds<Pixels>>,
    calendar_track_anchor: Option<Bounds<Pixels>>,
    calendar_offset_anchor: Option<f32>,
    calendar_page_anchor_offset: Option<f32>,
    calendar_page_scrolled: bool,
    dst_mode: Option<String>,
    preview_opened_at: Option<Instant>,
    #[cfg(target_os = "macos")]
    preview_clipboard: Option<preview_pasteboard::Restore>,
    finished: bool,
}
impl Probe {
    pub(crate) fn new(out: &Path) -> Self {
        let dst_mode = probe_dst_mode();
        let stage = if dst_mode.is_some() { 200 } else { 0 };
        Self {
            out: out.to_path_buf(),
            started: Instant::now(),
            stage,
            cases: vec![],
            page_index: 0,
            viewport: None,
            reader_scroll_retries: 0,
            zh_fallback_back: None,
            settings_draw_step: 0,
            settings_draw_wait: false,
            settings_draw_restore: None,
            stats_probe_retries: 0,
            plan_stats_revision: None,
            skill_occ_id: None,
            skill_occ_locate_index: None,
            iteration_mock: None,
            iteration_ids: Vec::new(),
            iteration_target_id: None,
            calendar_axis_anchor: None,
            calendar_grid_anchor: None,
            calendar_date_anchor: None,
            calendar_track_anchor: None,
            calendar_offset_anchor: None,
            calendar_page_anchor_offset: None,
            calendar_page_scrolled: false,
            dst_mode,
            preview_opened_at: None,
            #[cfg(target_os = "macos")]
            preview_clipboard: None,
            finished: false,
        }
    }
    fn report(&self, passed: Option<bool>, error: Option<String>) -> Result<()> {
        fs::write(
            self.out.join("ui-smoke-report.json"),
            serde_json::to_vec_pretty(&json!({
                "passed": passed,
                "error": error,
                "stage": self.stage,
                "elapsed_ms": self.started.elapsed().as_millis(),
                "cases": self.cases,
                "hidden_window": true,
                "actual_window": true,
                "viewport": self.viewport.map(|(width, height)| json!({"width": width, "height": height})),
                "mouse_keyboard_visual_verified": false,
                "independent_review": false
            }))?,
        )?;
        Ok(())
    }
    fn note(&mut self, name: &str, app: &AppView) -> Result<()> {
        self.cases.push(json!({
            "case": name,
            "passed": true,
            "elapsed_ms": self.started.elapsed().as_millis(),
            "page": app.page
        }));
        self.report(None, None)
    }
    fn note_with_details(&mut self, name: &str, app: &AppView, details: Value) -> Result<()> {
        self.cases.push(json!({
            "case": name,
            "passed": true,
            "elapsed_ms": self.started.elapsed().as_millis(),
            "page": app.page,
            "details": details
        }));
        self.report(None, None)
    }
    fn advance(&mut self) {
        self.stage += 1;
    }
    fn draw(window: &Window, cx: &mut Context<AppView>) {
        cx.notify();
        let handle = window.window_handle();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| window.draw(cx).clear(cx));
        });
    }
    fn step(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        ensure!(
            self.started.elapsed() < Duration::from_secs(60),
            "UI smoke timeout at stage {}",
            self.stage
        );
        if self.stage >= 200 {
            return self.step_focus_calendar_dst(app, window, cx);
        }
        match self.stage {
            0 => {
                if !app.cards_ready() {
                    return Ok(false);
                }
                let viewport_size = window.viewport_size();
                if viewport_size.width <= px(0.) || viewport_size.height <= px(0.) {
                    if self.stats_probe_retries < 40 {
                        self.stats_probe_retries += 1;
                        window.resize(size(px(1240.), px(860.)));
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("UI smoke window has no viewport: {viewport_size:?}");
                }
                self.viewport = Some((
                    f32::from(viewport_size.width),
                    f32::from(viewport_size.height),
                ));
                self.note(
                    "hidden GPUI window created and first AppView frame rendered",
                    app,
                )?;
                self.advance();
            }
            1 => {
                if self.page_index >= PAGES.len() {
                    self.advance();
                    return Ok(false);
                }
                let target = PAGES[self.page_index];
                app.handle(Action::Page(target.into()), window, cx);
                ensure!(app.page == target, "page navigation failed: {target}");
                if target == "stats" {
                    crate::stats_ui::calendar_probe_self_check()?;
                    if let Some(calendar_focus) = app.stats.calendar_focus.as_ref() {
                        ensure!(
                            !calendar_focus.is_focused(window),
                            "calendar grid focus handle is shared with the page root focus"
                        );
                    }
                }
                self.note(&format!("navigate to {target}"), app)?;
                self.page_index += 1;
                if self.page_index == PAGES.len() {
                    self.advance();
                }
            }
            2 => {
                app.open_assistant(window, cx);
                ensure!(app.assistant_open, "assistant did not open");
                self.note("assistant opens", app)?;
                app.assistant_open = false;
                app.lib.set_setting("assistant_open", "false")?;
                cx.notify();
                self.note("assistant closes", app)?;
                self.advance();
            }
            3 => {
                app.handle(Action::Page("flashcard".into()), window, cx);
                ensure!(app.page == "flashcard", "return to flashcard failed");
                self.note("return to flashcard", app)?;
                self.advance();
            }
            4 => {
                app.handle(Action::Page("settings".into()), window, cx);
                ensure!(
                    app.ui_lang == UiLang::Zh,
                    "new library should default to Chinese"
                );
                app.handle(Action::UiLanguage("es".into()), window, cx);
                let reopened = Library::open(app.lib.root.clone())?;
                ensure!(
                    app.ui_lang == UiLang::Es && UiLang::from_library(&reopened) == UiLang::Es,
                    "Spanish UI setting did not apply immediately and persist"
                );
                self.note("Spanish interface applies and persists", app)?;
                for code in ["es-ES", "es-es", "ES"] {
                    app.lib
                        .set_setting(clarora_gpui::ui_language::SETTING, code)?;
                    ensure!(
                        UiLang::from_library(&reopened) == UiLang::Es,
                        "Spanish interface setting was not recognized: {code}"
                    );
                }
                app.lib
                    .set_setting(clarora_gpui::ui_language::SETTING, "es")?;
                self.note("Spanish interface locale variants load", app)?;
                self.advance();
            }
            5 => {
                app.handle(Action::Page("video".into()), window, cx);
                ensure!(
                    app.page == "video" && app.ui_lang == UiLang::Es,
                    "language lost during navigation"
                );
                self.note("navigate to video in Spanish", app)?;
                self.advance();
            }
            6 => {
                app.handle(Action::Page("settings".into()), window, cx);
                app.handle(Action::UiLanguage("zh".into()), window, cx);
                let reopened = Library::open(app.lib.root.clone())?;
                ensure!(
                    app.ui_lang == UiLang::Zh && UiLang::from_library(&reopened) == UiLang::Zh,
                    "Chinese interface did not restore immediately and persist"
                );
                self.note("Chinese interface restores and persists", app)?;
                self.advance();
            }
            7 => {
                // Regression: an automatic audio background must never be sent
                // after switching to video learning.
                app.handle(Action::Page("listening".into()), window, cx);
                app.set(crate::InputKey::Question, "", window, cx);
                app.audio.current_id = "ui-smoke-audio".into();
                app.audio.cues = vec![Cue {
                    track: None,
                    start: 0.,
                    end: 1.,
                    text: "Audio only sentence.".into(),
                }];
                app.assistant.references.clear();
                app.assistant.auto_background = false;
                app.assistant.pending_auto_background = false;
                app.assistant.draft_initialized = false;
                app.handle(Action::Assistant, window, cx);
                ensure!(
                    app.assistant_open
                        && app.assistant.auto_background
                        && app.assistant.references.len() == 1
                        && app.assistant.references[0].kind == ReferenceKind::TranscriptBackground
                        && app.assistant.references[0].source.as_deref()
                            == Some("audio:ui-smoke-audio"),
                    "audio learning did not attach its automatic background: {:?}",
                    app.assistant.references
                );
                app.handle(Action::Page("video".into()), window, cx);
                ensure!(
                    app.page == "video"
                        && app.assistant.references.is_empty()
                        && !app.assistant.auto_background
                        && app.assistant.pending_auto_background,
                    "cross-page navigation kept the previous audio background: {:?}",
                    app.assistant.references
                );
                app.video.set_cues(vec![Cue {
                    track: None,
                    start: 0.,
                    end: 1.,
                    text: "Video only sentence.".into(),
                }]);
                app.refresh_auto_background(cx)?;
                ensure!(
                    app.assistant.references.len() == 1
                        && app.assistant.references[0].kind == ReferenceKind::TranscriptBackground
                        && app.assistant.references[0]
                            .source
                            .as_deref()
                            .is_some_and(|source| {
                                source.starts_with("video:") || source.starts_with("video-file:")
                            })
                        && app.assistant.auto_background
                        && !app.assistant.pending_auto_background,
                    "video cues did not replace the automatic background: {:?}",
                    app.assistant.references
                );
                self.note(
                    "audio→video replaces the automatic background after cues load",
                    app,
                )?;
                // An explicit selection and an unsent question draft survive
                // page switches unchanged.
                let explicit = Reference {
                    text: "Video selection.".into(),
                    kind: ReferenceKind::SelectedSubtitle,
                    source: Some("video:ui-smoke".into()),
                    revision: Some("ui-smoke-revision".into()),
                };
                app.set(crate::InputKey::Question, "keep my draft", window, cx);
                app.assistant.references = vec![explicit.clone()];
                app.assistant.auto_background = false;
                app.assistant.pending_auto_background = false;
                app.handle(Action::Page("listening".into()), window, cx);
                ensure!(
                    app.assistant.references == vec![explicit.clone()],
                    "cross-page navigation dropped an explicit selection or unsent draft"
                );
                app.set(crate::InputKey::Question, "", window, cx);
                app.handle(Action::Page("video".into()), window, cx);
                ensure!(
                    app.assistant.references == vec![explicit],
                    "an explicit selection was dropped when the question draft was empty"
                );
                self.note("explicit selection survives cross-page navigation", app)?;
                app.assistant.references.clear();
                app.assistant.auto_background = false;
                app.assistant.pending_auto_background = false;
                app.assistant.draft_initialized = true;
                app.persist_assistant_references()?;
                self.advance();
            }
            8 => {
                app.handle(Action::Page("plan".into()), window, cx);
                app.reload_study_plans();
                let plan = app
                    .active_study_plan()
                    .cloned()
                    .context("UI smoke fixture is missing its study plan")?;
                let chapter_idx = app.study_plan.chapter_idx;
                let station_idx = app.study_plan.station_idx;
                let item_id = plan
                    .chapters
                    .get(chapter_idx)
                    .and_then(|chapter| chapter.stations.get(station_idx))
                    .and_then(|station| station.next_undone())
                    .map(|item| item.id.clone())
                    .context("UI smoke study plan has no next task")?;
                app.handle(
                    Action::StudyPlan(crate::study_plan_ui::Command::ToggleItem(item_id)),
                    window,
                    cx,
                );
                ensure!(
                    app.study_plan.chapter_idx == chapter_idx
                        && app.study_plan.station_idx == station_idx,
                    "manual completion moved away before the next-station action was visible"
                );
                let saved = clarora_gpui::study_plan::store::list_plans(&app.lib)?
                    .into_iter()
                    .find(|saved| saved.id == plan.id)
                    .context("UI smoke study plan disappeared")?;
                ensure!(
                    saved
                        .chapters
                        .get(chapter_idx)
                        .and_then(|chapter| chapter.stations.get(station_idx))
                        .is_some_and(|station| station.done_count() == 1),
                    "manual completion was not persisted"
                );
                app.handle(Action::Page("listening".into()), window, cx);
                app.handle(Action::Page("plan".into()), window, cx);
                ensure!(
                    app.page == "plan"
                        && app.study_plan.chapter_idx == chapter_idx
                        && app.study_plan.station_idx == station_idx,
                    "returning from material did not reopen the same station"
                );
                let next = (station_idx + 1).min(
                    plan.chapters
                        .get(chapter_idx)
                        .map(|chapter| chapter.stations.len().saturating_sub(1))
                        .unwrap_or(0),
                );
                app.handle(
                    Action::StudyPlan(crate::study_plan_ui::Command::SelectStation(next)),
                    window,
                    cx,
                );
                ensure!(
                    app.study_plan.station_idx == next,
                    "continuing to the next station did not update navigation"
                );
                self.note("study roadmap keeps selection and continues", app)?;
                self.advance();
            }
            9 => {
                // The full-size preview keeps the stored path (so copy works)
                // and closing it clears the overlay.
                app.handle(Action::Page("stats".into()), window, cx);
                let stored = app
                    .focus_notes
                    .iter()
                    .find_map(|note| note.images.first().cloned())
                    .context("UI smoke fixture is missing a focus-note image")?;
                app.handle(Action::FocusNotePreview(stored.clone()), window, cx);
                ensure!(
                    app.focus_note_preview
                        .as_ref()
                        .is_some_and(|preview| preview.stored == stored),
                    "focus note preview did not keep its stored image path"
                );
                app.handle(Action::FocusNotePreviewClose, window, cx);
                ensure!(
                    app.focus_note_preview.is_none(),
                    "focus note preview did not close"
                );
                self.note("focus note preview keeps its path and closes", app)?;

                // Editing a saved note loads its body/image drafts, updates in
                // place, and cancel discards changes without touching storage.
                let original = app
                    .focus_notes
                    .iter()
                    .find(|note| note.images.contains(&stored))
                    .cloned()
                    .context("UI smoke fixture is missing its focus note")?;
                app.handle(Action::FocusNoteEdit(original.id.clone()), window, cx);
                ensure!(
                    app.focus_note_editing.as_deref() == Some(original.id.as_str())
                        && app.focus_note_open
                        && app.value(crate::InputKey::FocusNoteEdit, cx) == original.body
                        && app.focus_note_edit_images.len() == original.images.len(),
                    "focus note edit did not load the saved note into the editor"
                );
                app.set(
                    crate::InputKey::FocusNoteEdit,
                    "UI smoke 已编辑想法",
                    window,
                    cx,
                );
                app.handle(Action::FocusNoteSave, window, cx);
                let updated = app
                    .focus_notes
                    .iter()
                    .find(|note| note.id == original.id)
                    .cloned()
                    .context("edited focus note disappeared from memory")?;
                ensure!(
                    app.focus_note_editing.is_none()
                        && updated.body == "UI smoke 已编辑想法"
                        && updated.created_ms == original.created_ms
                        && updated.images == original.images,
                    "focus note edit did not update in place"
                );
                let reopened = Library::open(app.lib.root.clone())?;
                ensure!(
                    focus_notes::list(&reopened, 10)?
                        .iter()
                        .any(|note| note.id == original.id
                            && note.body == updated.body
                            && note.images == updated.images),
                    "edited focus note was not persisted"
                );
                app.handle(Action::FocusNoteEdit(original.id.clone()), window, cx);
                app.set(crate::InputKey::FocusNoteEdit, "不应保存", window, cx);
                app.handle(Action::FocusNoteRemoveImage(0), window, cx);
                ensure!(
                    app.focus_note_edit_images.is_empty() && app.focus_note_images.is_empty(),
                    "focus note image removal targeted the wrong draft"
                );
                app.handle(Action::FocusNoteEditCancel, window, cx);
                ensure!(
                    app.focus_note_editing.is_none()
                        && app.value(crate::InputKey::FocusNoteEdit, cx).is_empty()
                        && app.focus_notes.iter().any(|note| {
                            note.id == original.id
                                && note.body == updated.body
                                && note.images == original.images
                        }),
                    "cancelling focus note edit changed the saved note"
                );
                let reopened = Library::open(app.lib.root.clone())?;
                ensure!(
                    focus_notes::list(&reopened, 10)?
                        .iter()
                        .any(|note| note.id == original.id
                            && note.images == original.images
                            && note.images.iter().all(|image| {
                                focus_notes::image_path(&reopened, image)
                                    .is_ok_and(|path| path.is_file())
                            })),
                    "cancelling focus note edit deleted a stored image"
                );
                self.note("focus note edit updates in place and cancel discards", app)?;

                // New-note and edit drafts are independent, and switching edit
                // target is rejected until the active edit is saved or cancelled.
                app.set(crate::InputKey::FocusNote, "UI smoke 新建草稿", window, cx);
                app.add_focus_note_image(prepared_focus_note_image([220, 40, 40, 255])?)?;
                ensure!(
                    app.focus_note_images.len() == 1,
                    "new focus note draft image was not added"
                );
                app.handle(Action::FocusNoteEdit(original.id.clone()), window, cx);
                ensure!(
                    app.focus_note_editing.as_deref() == Some(original.id.as_str())
                        && app.value(crate::InputKey::FocusNote, cx) == "UI smoke 新建草稿"
                        && app.focus_note_images.len() == 1
                        && app.focus_note_edit_images.len() == original.images.len(),
                    "edit mode overwrote the new-note draft"
                );
                let second =
                    focus_notes::save(&app.lib, "UI smoke 第二条想法", focus_timer::now_ms())?;
                app.focus_notes.insert(0, second.clone());
                app.focus_notes.truncate(100);
                app.set(
                    crate::InputKey::FocusNoteEdit,
                    "UI smoke 编辑草稿",
                    window,
                    cx,
                );
                app.handle(Action::FocusNoteEdit(second.id.clone()), window, cx);
                ensure!(
                    app.focus_note_editing.as_deref() == Some(original.id.as_str())
                        && app.value(crate::InputKey::FocusNoteEdit, cx) == "UI smoke 编辑草稿",
                    "switching edit target replaced the active edit draft"
                );
                app.handle(Action::FocusNoteEditCancel, window, cx);
                ensure!(
                    app.focus_note_editing.is_none()
                        && app.value(crate::InputKey::FocusNote, cx) == "UI smoke 新建草稿"
                        && app.focus_note_images.len() == 1
                        && app.value(crate::InputKey::FocusNoteEdit, cx).is_empty(),
                    "cancelling edit did not preserve the new-note draft"
                );

                // Deleting the actively edited note clears the edit draft and
                // input without disturbing the separate new-note draft.
                let doomed =
                    focus_notes::save(&app.lib, "UI smoke 待删除想法", focus_timer::now_ms())?;
                app.focus_notes.insert(0, doomed.clone());
                app.handle(Action::FocusNoteEdit(doomed.id.clone()), window, cx);
                app.set(crate::InputKey::FocusNoteEdit, "删除前草稿", window, cx);
                focus_notes::delete(&app.lib, &doomed.id)?;
                app.apply_focus_note_deleted(&doomed.id, window, cx);
                ensure!(
                    app.focus_note_editing.is_none()
                        && app.focus_note_edit_images.is_empty()
                        && app.value(crate::InputKey::FocusNoteEdit, cx).is_empty()
                        && app.focus_notes.iter().all(|note| note.id != doomed.id)
                        && app.value(crate::InputKey::FocusNote, cx) == "UI smoke 新建草稿"
                        && app.focus_note_images.len() == 1,
                    "deleting the edited note left stale edit state"
                );

                // A restore reload drops an edit draft whose note disappeared.
                let before_reload = app.focus_notes.clone();
                app.handle(Action::FocusNoteEdit(original.id.clone()), window, cx);
                app.set(crate::InputKey::FocusNoteEdit, "恢复中的草稿", window, cx);
                app.focus_notes.retain(|note| note.id != original.id);
                app.reconcile_focus_note_edit_after_reload(window, cx);
                ensure!(
                    app.focus_note_editing.is_none()
                        && app.focus_note_edit_images.is_empty()
                        && app.value(crate::InputKey::FocusNoteEdit, cx).is_empty(),
                    "restore reload kept an edit draft whose note disappeared"
                );
                app.focus_notes = before_reload;

                // Closing saves the new draft once, blocks on an invalid edit,
                // then saves the fixed edit without duplicating the new draft.
                app.set(crate::InputKey::FocusNote, "UI smoke 关闭草稿", window, cx);
                app.focus_note_images.clear();
                app.handle(Action::FocusNoteEdit(original.id.clone()), window, cx);
                app.set(
                    crate::InputKey::FocusNoteEdit,
                    "长".repeat(focus_notes::MAX_CHARS + 1),
                    window,
                    cx,
                );
                let drafts_before = focus_notes::list(&app.lib, 100)?
                    .iter()
                    .filter(|note| note.body == "UI smoke 关闭草稿")
                    .count();
                ensure!(
                    !app.prepare_close(cx)
                        && app.focus_note_editing.as_deref() == Some(original.id.as_str())
                        && app.chat_closing.is_none(),
                    "invalid edit did not block closing cleanly"
                );
                ensure!(
                    focus_notes::list(&app.lib, 100)?
                        .iter()
                        .filter(|note| note.body == "UI smoke 关闭草稿")
                        .count()
                        == drafts_before + 1,
                    "closing did not save the new-note draft exactly once"
                );
                app.set(
                    crate::InputKey::FocusNoteEdit,
                    "UI smoke 关闭自动保存",
                    window,
                    cx,
                );
                ensure!(
                    !app.prepare_close(cx)
                        && app.focus_note_editing.is_none()
                        && app.focus_note_edit_images.is_empty()
                        && app.chat_closing.is_some(),
                    "closing did not auto-save the fixed edit draft"
                );
                let closed_notes = focus_notes::list(&app.lib, 100)?;
                ensure!(
                    closed_notes
                        .iter()
                        .filter(|note| note.body == "UI smoke 关闭草稿")
                        .count()
                        == drafts_before + 1,
                    "edit draft changes duplicated the saved new-note draft"
                );
                ensure!(
                    closed_notes.iter().any(|note| {
                        note.id == original.id
                            && note.body == "UI smoke 关闭自动保存"
                            && note.images == original.images
                    }),
                    "closing did not persist the edited note"
                );
                app.chat_closing = None;
                app.set(crate::InputKey::FocusNote, "", window, cx);
                app.focus_note_close_saved = None;
                if app.focus_note_open {
                    app.handle(Action::FocusNoteToggle, window, cx);
                }
                self.note(
                    "focus note drafts stay isolated and close flushes edit safely",
                    app,
                )?;
                self.advance();
            }
            10 => {
                // Controlled hops after the previous stages already filled the
                // stack. Back must be a silent no-op when nothing is recorded.
                app.nav_history.clear();
                app.nav_forward.clear();
                let origin = app.page.clone();
                app.handle(Action::NavigateBack, window, cx);
                ensure!(
                    app.page == origin && app.nav_history.is_empty() && app.nav_forward.is_empty(),
                    "back with an empty history must not change the page"
                );

                // Re-selecting the current page is not a hop.
                app.handle(Action::Page(origin.clone()), window, cx);
                ensure!(
                    app.nav_history.is_empty() && app.nav_forward.is_empty(),
                    "same-page navigation pushed a history entry"
                );

                let first = if origin == "settings" {
                    "stats"
                } else {
                    "settings"
                };
                let second = if origin == "plan" || first == "plan" {
                    "stats"
                } else {
                    "plan"
                };
                app.handle(Action::Page(first.into()), window, cx);
                ensure!(
                    app.page == first
                        && app.nav_history.len() == 1
                        && app.nav_history[0].page == origin
                        && app.nav_forward.is_empty(),
                    "leaving a page did not push it: {:?}",
                    app.nav_history
                );
                // Staying on the same page never duplicates the entry.
                app.handle(Action::Page(first.into()), window, cx);
                ensure!(
                    app.nav_history.len() == 1,
                    "navigating to the current page duplicated history"
                );
                app.handle(Action::Page(second.into()), window, cx);
                ensure!(
                    app.page == second
                        && app.nav_history.len() == 2
                        && app.nav_history[0].page == origin
                        && app.nav_history[1].page == first
                        && app.nav_forward.is_empty(),
                    "multi-hop history is out of order: {:?}",
                    app.nav_history
                );

                // Going back pops the entry instead of recording a new hop.
                app.handle(Action::NavigateBack, window, cx);
                ensure!(
                    app.page == first
                        && app.nav_history.len() == 1
                        && app.nav_history[0].page == origin
                        && app.nav_forward.len() == 1
                        && app.nav_forward[0].page == second,
                    "back did not return to the previous page or record forward: {:?}",
                    app.nav_history
                );
                app.handle(Action::NavigateForward, window, cx);
                ensure!(
                    app.page == second
                        && app.nav_history.len() == 2
                        && app.nav_history[0].page == origin
                        && app.nav_history[1].page == first
                        && app.nav_forward.is_empty(),
                    "forward did not restore the page and back history: {:?}",
                    app.nav_history
                );
                app.handle(Action::NavigateBack, window, cx);
                app.handle(Action::NavigateBack, window, cx);
                ensure!(
                    app.page == origin
                        && app.nav_history.is_empty()
                        && app.nav_forward.len() == 2
                        && app.nav_forward[0].page == second
                        && app.nav_forward[1].page == first,
                    "second back did not reach the origin page"
                );
                app.handle(Action::NavigateBack, window, cx);
                ensure!(
                    app.page == origin && app.nav_history.is_empty() && app.nav_forward.len() == 2,
                    "back exhausted the history unexpectedly"
                );
                app.handle(Action::Page(first.into()), window, cx);
                ensure!(
                    app.page == first
                        && app.nav_history.len() == 1
                        && app.nav_history[0].page == origin
                        && app.nav_forward.is_empty(),
                    "normal navigation did not clear forward history"
                );

                self.note(
                    "global back/forward stack records hops, ignores same-page, restores forward history, and clears it on new hops",
                    app,
                )?;
                self.advance();
            }
            11 => {
                // Regression: video word with BOTH an annotation AND a saved flashcard
                // must never panic from duplicate `.tooltip(...)`, annotated words must
                // align vertically with unannotated words on the same line, and cross-cue
                // selection must keep the second line's leading word while skipping Chinese.
                app.assistant_open = false;
                app.handle(Action::Page("video".into()), window, cx);
                app.video.tab = 0;
                app.video.transcript_open = false;
                let cues = vec![
                    Cue::with_parts(
                        0.0,
                        4.0,
                        "Oh wow, that definitely qualifies as an interesting first day.",
                        "哇，那可真算得上是个有意思的上班第一天。",
                        Some(clarora_gpui::language::TargetLang::Zh),
                    ),
                    Cue::with_parts(
                        35.0,
                        38.5,
                        "Natural stuff survived only in niche",
                        "天然靛蓝只在小众",
                        Some(clarora_gpui::language::TargetLang::Zh),
                    ),
                    Cue::with_parts(
                        38.5,
                        42.0,
                        "applications and local traditions.",
                        "用途和地方传统中得以保留。",
                        Some(clarora_gpui::language::TargetLang::Zh),
                    ),
                ];
                app.video.set_cues(cues);
                let anchor = clarora_gpui::annotations::Anchor {
                    start: 0.0,
                    end: 4.0,
                    quote: "qualifies as".into(),
                    cue_text: "Oh wow, that definitely qualifies as an interesting first day."
                        .into(),
                };
                app.video.annotations = vec![clarora_gpui::annotations::Annotation::new(
                    "video",
                    "ui-smoke-video-ann",
                    &anchor,
                    "算得上是",
                )];
                app.video.rebuild_annotation_cues();
                // Mark the exact same cue range as saved flashcard so "qualifies" has BOTH
                // an annotation and a saved flashcard tooltip.
                app.video_saved = vec![clarora_gpui::clip_marks::Range {
                    start: 0.0,
                    end: 4.0,
                    inferred: false,
                    saved: clarora_gpui::clip_marks::Saved {
                        kind: "video".into(),
                        id: "ui-smoke-video-card".into(),
                        front: "qualifies as".into(),
                        media: String::new(),
                        start: 0.0,
                        end: 4.0,
                    },
                }];
                app.subtitle_text.borrow_mut().documents(
                    clarora_gpui::subtitle_selection::Document::new(
                        app.audio.current_id.clone(),
                        &app.audio.cues,
                    ),
                    clarora_gpui::subtitle_selection::Document::new(
                        "ui-smoke-video".into(),
                        &app.video.cues,
                    ),
                );
                // Exercise Skill purple underline rendering in both the annotated
                // and plain video subtitle cells before replacing this fixture.
                let underline_dir = app.lib.root.join("ui-smoke-video-underlines");
                fs::create_dir_all(&underline_dir)?;
                for pattern in ["in niche", "qualifies as"] {
                    let book = clarora_gpui::learning_skills::SkillBook::load(&underline_dir)?;
                    let _ = book.upsert(
                        &underline_dir,
                        &clarora_gpui::learning_skills::Skill {
                            id: String::new(),
                            title: pattern.into(),
                            summary: "视频下划线测试".into(),
                            examples: vec![],
                            patterns: vec![pattern.into()],
                            sources: vec![],
                            enabled: true,
                        },
                    )?;
                }
                app.learning_skills
                    .set_book(clarora_gpui::learning_skills::SkillBook::load(
                        &underline_dir,
                    )?);
                app.video.scroll.scroll_to(ListOffset {
                    item_ix: 0,
                    offset_in_item: px(0.),
                });
                Self::draw(window, cx);
                self.advance();
            }
            12 => {
                // Verify real GPUI layout of annotated + saved video word succeeded without
                // panicking and that annotated words do not shift vertically above siblings.
                let fragments = app
                    .subtitle_text
                    .borrow()
                    .probe_fragments(subtitle_text_ui::Surface::Video);
                ensure!(
                    !fragments.is_empty(),
                    "video cue fragments were not prepainted in VideoStudyPanel"
                );
                let doc = clarora_gpui::subtitle_selection::Document::new(
                    "ui-smoke-video".into(),
                    &app.video.cues,
                );
                let def_range = doc.cues[0].words[3].clone(); // "definitely" (plain)
                let qual_range = doc.cues[0].words[4].clone(); // "qualifies" (annotated + saved)
                if let (Some((_, def_bounds)), Some((_, qual_bounds))) = (
                    fragments.iter().find(|(r, _)| *r == def_range),
                    fragments.iter().find(|(r, _)| *r == qual_range),
                ) {
                    // Only compare when both words sit on the same wrapped line.
                    if (f32::from(def_bounds.top()) - f32::from(qual_bounds.top())).abs() < 12.0 {
                        let dy = (f32::from(def_bounds.top()) - f32::from(qual_bounds.top())).abs();
                        ensure!(
                            dy <= 1.0,
                            "annotated word vertically shifted vs sibling word: dy={dy}px (plain={def_bounds:?}, annotated={qual_bounds:?})"
                        );
                    }
                }
                // Cross-cue selection from "in niche" (cue 1) through "applications" (cue 2).
                let start = doc.text.find("in niche").context("missing 'in niche'")?;
                let end = doc
                    .text
                    .find("applications")
                    .context("missing 'applications'")?
                    + "applications".len();
                app.subtitle_text.borrow_mut().select_doc_range(
                    subtitle_text_ui::Surface::Video,
                    start,
                    end,
                );
                let sel = app
                    .subtitle_text
                    .borrow()
                    .annotation_selection_video()
                    .context("cross-cue video annotation selection returned None")?;
                ensure!(
                    sel.0 == 1 && sel.1 == 2 && sel.2 == "in niche applications",
                    "cross-cue video selection dropped leading word or leaked Chinese: {sel:?}"
                );
                app.subtitle_text.borrow_mut().clear();

                // Long-video (2,000 cues) O(1) active_at + cached has_translation + skill match_cache invalidation.
                let mut long_cues = Vec::with_capacity(2000);
                for i in 0..2000usize {
                    let s = i as f64 * 1.5;
                    long_cues.push(Cue {
                        track: None,
                        start: s,
                        end: s + 1.3,
                        text: format!("Long lecture sentence {i}."),
                    });
                }
                app.video.set_cues(long_cues);
                ensure!(
                    !app.video
                        .has_translation(clarora_gpui::language::TargetLang::Zh)
                        && !app
                            .video
                            .has_translation(clarora_gpui::language::TargetLang::Es),
                    "cached has_translation mismatch on English-only long video"
                );
                for t in [
                    0.1,
                    1.35,
                    1.6,
                    3.1,
                    1500.0 * 1.5 + 0.4,
                    1501.0 * 1.5 + 0.4,
                    9999.0,
                ] {
                    let expected = video_subtitles::active(&app.video.cues, t);
                    let actual = app.video.active_at(t);
                    ensure!(
                        actual == expected,
                        "VideoState::active_at({t})={actual:?} != video_subtitles::active={expected:?}"
                    );
                    app.video.active = actual;
                }
                // SkillBook match_cache must clear when set_book replaces the book.
                let skill_dir = app.lib.root.join("ui-smoke-skills");
                fs::create_dir_all(&skill_dir)?;
                let book = clarora_gpui::learning_skills::SkillBook::load(&skill_dir)?;
                let _ = book.upsert(
                    &skill_dir,
                    &clarora_gpui::learning_skills::Skill {
                        id: String::new(),
                        title: "in niche".into(),
                        summary: "小众领域".into(),
                        examples: vec![],
                        patterns: vec!["in niche".into()],
                        sources: vec![],
                        enabled: true,
                    },
                )?;
                let loaded = clarora_gpui::learning_skills::SkillBook::load(&skill_dir)?;
                app.learning_skills.set_book(loaded);
                ensure!(
                    app.learning_skills
                        .cached_matches("Survived only in niche markets.")
                        .len()
                        == 1,
                    "skill match_cache did not return match after set_book"
                );
                let text = "Survived only in niche markets.";
                let ranges = app.skill_match_ranges(text);
                ensure!(
                    ranges.len() == 1 && &text[ranges[0].clone()] == "in niche",
                    "skill range helper returned wrong byte range: {ranges:?}"
                );
                ensure!(
                    app.skill_word_matches(text) == vec![false, false, true, true, false],
                    "skill word-underline flags did not mark matched words: {:?}",
                    app.skill_word_matches(text)
                );
                app.learning_skills
                    .set_book(clarora_gpui::learning_skills::SkillBook::default());
                ensure!(
                    app.learning_skills
                        .cached_matches("Survived only in niche markets.")
                        .is_empty(),
                    "skill match_cache returned stale match after set_book cleared book"
                );

                self.note(
                    "video double-tooltip safety, baseline alignment, cross-cue selection, long-video caches, and skill cache invalidation",
                    app,
                )?;
                self.advance();
            }
            13 => {
                // Regression: single-turn assistant answer must scroll vertically when
                // overflowing (`card.flex_shrink_0()`), and Markdown tables must allow
                // horizontal scrolling (`overflow.x = Scroll`).
                ensure!(
                    assistant_history_ui::answer_table_style().overflow.x
                        == Some(gpui::Overflow::Scroll),
                    "assistant markdown table lost horizontal scroll style"
                );
                if !app.assistant_open {
                    app.open_assistant(window, cx);
                    app.assistant.slide = None;
                    app.assistant.slide_position = 1.;
                }
                if app.chat.is_loading() || app.chat.context != clarora_gpui::assistant::CONTEXT {
                    return Ok(false);
                }
                let mut long_answer = String::from(
                    "| Col A | Col B | Col C | Col D | Col E |\n|---|---|---|---|---|\n| alpha | beta | gamma | delta | epsilon |\n\n",
                );
                for i in 1..=65 {
                    long_answer.push_str(&format!(
                        "{i}. Detailed explanation line {i} verifying single-turn vertical scrolling inside the assistant sidebar.\n\n"
                    ));
                }
                app.chat.history = vec![
                    json!({"role": "user", "content": "请详细拆解这段长句子的语法和词汇用法"}),
                    json!({"role": "assistant", "content": long_answer}),
                ];
                app.sync_assistant_history(cx);
                Self::draw(window, cx);
                self.advance();
            }
            14 => {
                // gpui-kit 1.0 TextView::markdown parses Markdown asynchronously on
                // first mount; pump draws until the parsed 65-line answer lays out
                // (bounded so a real scroll regression still fails promptly).
                let max_h = app.assistant.scroll.max_offset().y;
                if max_h <= px(50.) && self.started.elapsed() < Duration::from_secs(8) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let scroll_bounds = app.assistant.scroll.bounds();
                let item0_bounds = app.assistant.scroll.bounds_for_item(0);
                let history_len = app.chat.history.len();
                let has_view = app.assistant.history_view.is_some();
                ensure!(
                    max_h > px(50.),
                    "single-turn assistant answer cannot scroll vertically (max_offset.y={max_h:?}, scroll_bounds={scroll_bounds:?}, item0_bounds={item0_bounds:?}, history_len={history_len}, has_view={has_view}, assistant_open={}, width={})",
                    app.assistant_open,
                    app.assistant_width
                );
                app.assistant.scroll.set_offset(point(px(0.), -px(80.)));
                Self::draw(window, cx);
                self.advance();
            }
            15 => {
                let offset_y = app.assistant.scroll.offset().y;
                ensure!(
                    offset_y < px(-10.),
                    "single-turn assistant scroll offset did not persist after scroll (y={offset_y:?})"
                );
                self.note(
                    "single-turn assistant answer scrolls vertically and keeps table horizontal scroll",
                    app,
                )?;
                app.assistant_open = false;

                // Regression: video flashcard renders video stage + subtitles + blind mode.
                app.handle(Action::Page("flashcard".into()), window, cx);
                if let Some(pos) = app
                    .cards
                    .iter()
                    .position(|card| card.kind == "video" && card.id == "ui-smoke-video-card")
                {
                    app.index = pos;
                }
                let card = app
                    .current_card()
                    .context("video flashcard fixture missing from review queue")?;
                ensure!(
                    card.kind == "video",
                    "expected video flashcard, got {}",
                    card.kind
                );
                app.card_playback.mode =
                    clarora_gpui::flashcard_play_mode::FlashcardPlayMode::BlindThenReveal {
                        blind: 2,
                        reveal: 2,
                    };
                Self::draw(window, cx);
                self.advance();
            }
            16 => {
                ensure!(
                    app.page == "flashcard"
                        && app.current_card().is_some_and(|card| card.kind == "video"),
                    "video flashcard did not stay active after native draw"
                );
                self.note(
                    "video flashcard with subtitles and blind-listening mode draws cleanly",
                    app,
                )?;
                self.advance();
            }
            17 => {
                // Regression: long reflowing EPUB pages inside the document reader
                // must stay bounded by the viewport and scroll vertically, while a
                // matching learning Skill renders its inline underline marker.
                let skill_dir = app.lib.root.join("ui-smoke-reading-skills");
                fs::create_dir_all(&skill_dir)?;
                let skill_book = clarora_gpui::learning_skills::SkillBook::load(&skill_dir)?;
                let _ = skill_book.upsert(
                    &skill_dir,
                    &clarora_gpui::learning_skills::Skill {
                        id: String::new(),
                        title: "expect 的常见句型".into(),
                        summary: "expect to do".into(),
                        examples: vec![],
                        patterns: vec!["expect".into()],
                        sources: vec![],
                        enabled: true,
                    },
                )?;
                app.learning_skills
                    .set_book(clarora_gpui::learning_skills::SkillBook::load(&skill_dir)?);
                ensure!(
                    !app.learning_skills
                        .cached_matches("We expect to take the time we need to get this right.")
                        .is_empty(),
                    "reading skill fixture did not match expect"
                );
                let mut html = String::from(
                    "<!doctype html><html><head><title>Long EPUB Scroll Regression</title></head><body><article><h1>Long EPUB Scroll Regression</h1><p>We expect to take the time we need to get this right.</p>",
                );
                for i in 0..40 {
                    html.push_str(&format!(
                        "<p>Paragraph {i} keeps enough words in this article so that the reflowing document reader grows taller than the viewport and must scroll vertically instead of stretching to its full content height.</p>"
                    ));
                }
                html.push_str("</article></body></html>");
                let cancel = clarora_gpui::process::cancel_token();
                let epub = clarora_gpui::web_doc::build_epub_from_html(
                    &app.lib,
                    &html,
                    "https://example.com/long-epub-scroll-regression",
                    false,
                    &cancel,
                )?;
                let reading = clarora_gpui::ebook::open(&app.lib, &epub, false, &cancel)?;
                ensure!(
                    reading
                        .book
                        .pages
                        .iter()
                        .map(|page| page.blocks.len())
                        .sum::<usize>()
                        >= 40,
                    "long EPUB fixture did not preserve its 40 paragraphs"
                );
                app.reading.document_text = reading.full_text();
                app.reading.pdf_path = Some(epub);
                app.reading.pdf_image = None;
                app.reading.pdf_bookmarks.clear();
                app.reading.library_open = false;
                app.reading.toc_open = false;
                app.reading.ebook_reading = Some(reading);
                app.page = "pdf".into();
                app.page_scroll.set_offset(point(px(0.), px(0.)));
                Self::draw(window, cx);
                self.note("long EPUB document reader opens", app)?;
                self.advance();
            }
            18 => {
                let max_h = app.page_scroll.max_offset().y;
                if max_h <= px(100.) {
                    if self.reader_scroll_retries < 60 {
                        self.reader_scroll_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    ensure!(
                        max_h > px(100.),
                        "long EPUB document reader cannot scroll vertically (max_offset.y={max_h:?}, bounds={:?}, retries={})",
                        app.page_scroll.bounds(),
                        self.reader_scroll_retries
                    );
                }
                app.page_scroll.set_offset(point(px(0.), px(-80.)));
                Self::draw(window, cx);
                self.advance();
            }
            19 => {
                let offset_y = app.page_scroll.offset().y;
                ensure!(
                    offset_y <= px(-40.),
                    "long EPUB document reader scroll offset did not persist after scroll (y={offset_y:?})"
                );
                self.note("long EPUB document reader scrolls vertically", app)?;
                self.advance();
            }
            20 => {
                // Regression: ChineseFirst draws both the audio/text and video
                // flashcard paths unrevealed -> revealed, plus the no-Chinese
                // fallback. Each state is handed to a real native draw first.
                if app.page != "flashcard" {
                    app.handle(Action::Page("flashcard".into()), window, cx);
                    return Ok(false);
                }
                if !app.cards_ready() {
                    return Ok(false);
                }
                app.revealed = false;
                app.card_play_mode =
                    clarora_gpui::flashcard_play_mode::FlashcardPlayMode::ChineseFirst;
                let Some(pos) = app
                    .cards
                    .iter()
                    .position(|card| card.kind != "video" && !card.back.trim().is_empty())
                else {
                    anyhow::bail!(
                        "UI smoke fixture is missing an audio/text flashcard with back text"
                    );
                };
                app.index = pos;
                Self::draw(window, cx);
                self.advance();
            }
            21 => {
                ensure!(
                    app.page == "flashcard"
                        && app.card_play_mode.is_chinese_first()
                        && !app.revealed
                        && app.current_card().is_some_and(|card| {
                            card.kind != "video" && !card.back.trim().is_empty()
                        }),
                    "ChineseFirst audio/text flashcard did not stay active while unrevealed"
                );
                self.note(
                    "ChineseFirst audio/text flashcard unrevealed prompt draws cleanly",
                    app,
                )?;
                app.handle(Action::Flip, window, cx);
                ensure!(
                    app.revealed,
                    "ChineseFirst flip did not reveal the audio/text card"
                );
                Self::draw(window, cx);
                self.advance();
            }
            22 => {
                ensure!(
                    app.page == "flashcard"
                        && app.card_play_mode.is_chinese_first()
                        && app.revealed
                        && app.current_card().is_some_and(|card| card.kind != "video"),
                    "ChineseFirst audio/text flashcard did not stay revealed after native draw"
                );
                self.note(
                    "ChineseFirst audio/text flashcard revealed English draws cleanly",
                    app,
                )?;
                app.revealed = false;
                let Some(pos) = app
                    .cards
                    .iter()
                    .position(|card| card.kind == "video" && card.id == "ui-smoke-video-card")
                else {
                    anyhow::bail!("video flashcard fixture missing from review queue");
                };
                app.index = pos;
                Self::draw(window, cx);
                self.advance();
            }
            23 => {
                ensure!(
                    app.page == "flashcard"
                        && app.card_play_mode.is_chinese_first()
                        && !app.revealed
                        && app.current_card().is_some_and(|card| {
                            card.kind == "video" && !card.back.trim().is_empty()
                        }),
                    "ChineseFirst video flashcard did not capture its unrevealed frame"
                );
                self.note(
                    "ChineseFirst video flashcard unrevealed Chinese caption draws cleanly",
                    app,
                )?;
                app.handle(Action::Flip, window, cx);
                ensure!(
                    app.revealed,
                    "ChineseFirst flip did not reveal the video card"
                );
                Self::draw(window, cx);
                self.advance();
            }
            24 => {
                ensure!(
                    app.page == "flashcard"
                        && app.card_play_mode.is_chinese_first()
                        && app.revealed
                        && app.current_card().is_some_and(|card| card.kind == "video"),
                    "ChineseFirst video flashcard did not stay revealed after native draw"
                );
                self.note(
                    "ChineseFirst video flashcard revealed English and Chinese captions draw cleanly",
                    app,
                )?;
                // Fallback: no Chinese meaning must show the English front directly.
                app.revealed = false;
                let Some(pos) = app
                    .cards
                    .iter()
                    .position(|card| card.kind != "video" && !card.back.trim().is_empty())
                else {
                    anyhow::bail!(
                        "UI smoke fixture is missing an audio/text flashcard for fallback"
                    );
                };
                app.index = pos;
                if let Some(card) = app.cards.get_mut(pos) {
                    self.zh_fallback_back = Some((pos, card.back.clone()));
                    card.back.clear();
                }
                Self::draw(window, cx);
                self.advance();
            }
            25 => {
                ensure!(
                    app.page == "flashcard"
                        && app.card_play_mode.is_chinese_first()
                        && !app.revealed
                        && app
                            .current_card()
                            .is_some_and(|card| card.back.trim().is_empty()),
                    "ChineseFirst empty-back fallback was not active while unrevealed"
                );
                self.note(
                    "ChineseFirst flashcard without Chinese meaning falls back to English while unrevealed",
                    app,
                )?;
                app.handle(Action::Flip, window, cx);
                ensure!(
                    app.revealed,
                    "ChineseFirst flip did not reveal the fallback card"
                );
                Self::draw(window, cx);
                self.advance();
            }
            26 => {
                ensure!(
                    app.page == "flashcard"
                        && app.card_play_mode.is_chinese_first()
                        && app.revealed
                        && app
                            .current_card()
                            .is_some_and(|card| card.back.trim().is_empty()),
                    "ChineseFirst empty-back fallback did not stay revealed after native draw"
                );
                self.note(
                    "ChineseFirst flashcard without Chinese meaning falls back cleanly while revealed",
                    app,
                )?;
                self.advance();
            }
            27 => {
                // Regression: video flashcard subtitles can be hidden without
                // changing the regular video page's caption preference.
                if app.page != "flashcard" {
                    app.handle(Action::Page("flashcard".into()), window, cx);
                    return Ok(false);
                }
                if !app.cards_ready() {
                    return Ok(false);
                }
                app.card_play_mode = clarora_gpui::flashcard_play_mode::FlashcardPlayMode::Once;
                app.revealed = false;
                app.card_playback.clear();
                app.card_captions_enabled = true;
                app.lib.set_setting("flashcard_captions_enabled", "true")?;
                let Some(pos) = app
                    .cards
                    .iter()
                    .position(|card| card.kind == "video" && card.id == "ui-smoke-video-card")
                else {
                    anyhow::bail!("video flashcard fixture missing from review queue");
                };
                app.index = pos;
                let card = app
                    .current_card()
                    .context("video flashcard fixture missing from review queue")?;
                ensure!(
                    app.card_video_caption_text(&card)
                        .contains("Flooring includes tile, wood and carpet."),
                    "enabled video flashcard did not produce subtitle overlay text"
                );
                reset_caption_probe();
                Self::draw(window, cx);
                self.advance();
            }
            28 => {
                ensure!(
                    app.page == "flashcard"
                        && app.current_card().is_some_and(|card| card.kind == "video")
                        && app.card_captions_enabled,
                    "video flashcard caption baseline was not active after native draw"
                );
                ensure!(
                    caption_probe_bounds().is_some_and(
                        |bounds| bounds.size.width > px(0.) && bounds.size.height > px(0.)
                    ),
                    "video flashcard caption overlay was not laid out while enabled"
                );
                let video_captions_before = app.video.captions_enabled;
                let video_caption_setting_before = app.lib.setting("video_captions_enabled")?;
                app.handle(Action::CardCaptions, window, cx);
                ensure!(
                    !app.card_captions_enabled,
                    "CardCaptions did not hide video flashcard subtitles"
                );
                ensure!(
                    app.video.captions_enabled == video_captions_before,
                    "card caption toggle changed the regular video caption preference"
                );
                let reopened = Library::open(app.lib.root.clone())?;
                ensure!(
                    reopened.setting("flashcard_captions_enabled")? == "false",
                    "hidden video flashcard subtitle preference was not persisted"
                );
                ensure!(
                    reopened.setting("video_captions_enabled")? == video_caption_setting_before,
                    "card caption toggle changed the persisted regular video caption preference"
                );
                let card = app
                    .current_card()
                    .context("video flashcard disappeared after toggling captions")?;
                ensure!(
                    app.card_video_caption_text(&card).is_empty(),
                    "hidden video flashcard still produced caption overlay text"
                );
                self.note(
                    "video flashcard caption toggle hides overlay and persists",
                    app,
                )?;
                reset_caption_probe();
                Self::draw(window, cx);
                self.advance();
            }
            29 => {
                ensure!(
                    app.page == "flashcard"
                        && app.current_card().is_some_and(|card| card.kind == "video")
                        && !app.card_captions_enabled,
                    "video flashcard did not stay hidden after native draw"
                );
                ensure!(
                    caption_probe_bounds().is_none(),
                    "hidden video flashcard subtitle overlay was still mounted/painted"
                );
                app.handle(Action::Flip, window, cx);
                ensure!(app.revealed, "video flashcard did not reveal");
                let card = app
                    .current_card()
                    .context("video flashcard disappeared after revealing")?;
                ensure!(
                    app.card_video_caption_text(&card).is_empty(),
                    "revealed video flashcard reintroduced hidden subtitle overlay"
                );
                reset_caption_probe();
                Self::draw(window, cx);
                self.advance();
            }
            30 => {
                ensure!(
                    app.page == "flashcard" && app.revealed && !app.card_captions_enabled,
                    "revealed hidden video flashcard did not stay active after native draw"
                );
                ensure!(
                    caption_probe_bounds().is_none(),
                    "revealed video flashcard painted hidden subtitle overlay"
                );
                app.revealed = false;
                app.card_play_mode =
                    clarora_gpui::flashcard_play_mode::FlashcardPlayMode::ChineseFirst;
                let card = app
                    .current_card()
                    .context("video flashcard disappeared in ChineseFirst setup")?;
                ensure!(
                    app.card_video_caption_text(&card).is_empty(),
                    "ChineseFirst video flashcard ignored hidden subtitle preference"
                );
                reset_caption_probe();
                Self::draw(window, cx);
                self.advance();
            }
            31 => {
                ensure!(
                    app.page == "flashcard"
                        && app.card_play_mode.is_chinese_first()
                        && !app.revealed
                        && !app.card_captions_enabled,
                    "ChineseFirst hidden video flashcard did not stay active after native draw"
                );
                ensure!(
                    caption_probe_bounds().is_none(),
                    "ChineseFirst unrevealed video flashcard painted hidden subtitle overlay"
                );
                app.card_play_mode = clarora_gpui::flashcard_play_mode::FlashcardPlayMode::Once;
                app.handle(Action::CardCaptions, window, cx);
                ensure!(
                    app.card_captions_enabled,
                    "second CardCaptions toggle did not re-enable subtitles"
                );
                let reopened = Library::open(app.lib.root.clone())?;
                ensure!(
                    reopened.setting("flashcard_captions_enabled")? == "true",
                    "re-enabled video flashcard subtitle preference was not persisted"
                );
                let card = app
                    .current_card()
                    .context("video flashcard disappeared after enabling captions")?;
                ensure!(
                    app.card_video_caption_text(&card)
                        .contains("Flooring includes tile, wood and carpet."),
                    "re-enabled video flashcard did not produce subtitle overlay text"
                );
                let mode = clarora_gpui::flashcard_play_mode::FlashcardPlayMode::BlindThenReveal {
                    blind: 2,
                    reveal: 2,
                };
                app.card_play_mode = mode;
                app.card_playback.begin(
                    clarora_gpui::flashcard_play_mode::target_key(&card.kind, &card.id),
                    mode,
                );
                ensure!(
                    app.card_blind_active_for(&card),
                    "blind mode was not active for the video flashcard caption check"
                );
                ensure!(
                    app.card_video_caption_text(&card).is_empty(),
                    "blind video flashcard leaked subtitle overlay although captions were enabled"
                );
                reset_caption_probe();
                Self::draw(window, cx);
                self.advance();
            }
            32 => {
                ensure!(
                    app.page == "flashcard"
                        && app.card_captions_enabled
                        && app.current_card().is_some_and(|card| {
                            card.kind == "video" && app.card_blind_active_for(&card)
                        }),
                    "blind video flashcard with captions enabled did not stay active after native draw"
                );
                ensure!(
                    caption_probe_bounds().is_none(),
                    "blind video flashcard painted subtitle overlay while captions were enabled"
                );
                app.handle(Action::CardRevealText, window, cx);
                let card = app
                    .current_card()
                    .context("video flashcard disappeared after early reveal")?;
                ensure!(
                    !app.card_blind_active_for(&card)
                        && app
                            .card_video_caption_text(&card)
                            .contains("Flooring includes tile, wood and carpet."),
                    "video flashcard caption did not return after blind reveal with captions enabled"
                );
                reset_caption_probe();
                Self::draw(window, cx);
                self.advance();
            }
            33 => {
                ensure!(
                    caption_probe_bounds().is_some_and(
                        |bounds| bounds.size.width > px(0.) && bounds.size.height > px(0.)
                    ),
                    "video flashcard caption overlay did not return after blind reveal"
                );
                let card = app
                    .current_card()
                    .context("video flashcard disappeared after caption layering check")?;
                let mut empty_card = card.clone();
                empty_card.front.clear();
                empty_card.back.clear();
                app.card_play_mode =
                    clarora_gpui::flashcard_play_mode::FlashcardPlayMode::ChineseFirst;
                ensure!(
                    app.card_video_caption_text(&empty_card).is_empty(),
                    "ChineseFirst video flashcard without text mounted hint-only caption overlay"
                );
                app.card_play_mode = clarora_gpui::flashcard_play_mode::FlashcardPlayMode::Once;
                app.card_playback.clear();
                self.note(
                    "video flashcard subtitle hide/show, persistence, ChineseFirst and blind-mode layering verified",
                    app,
                )?;
                reset_caption_probe();
                self.advance();
            }
            34 => {
                ensure!(
                    app.page == "flashcard" && app.card_captions_enabled,
                    "video flashcard caption baseline lost before non-video guard check"
                );
                let Some(pos) = app.cards.iter().position(|card| card.kind != "video") else {
                    anyhow::bail!("UI smoke fixture is missing a non-video flashcard");
                };
                app.index = pos;
                app.revealed = false;
                let enabled_before = app.card_captions_enabled;
                let setting_before = app.lib.setting("flashcard_captions_enabled")?;
                let video_setting_before = app.lib.setting("video_captions_enabled")?;
                app.handle(Action::CardCaptions, window, cx);
                let card = app
                    .current_card()
                    .context("non-video flashcard disappeared after guard check")?;
                ensure!(
                    card.kind != "video"
                        && app.card_captions_enabled == enabled_before
                        && app.lib.setting("flashcard_captions_enabled")? == setting_before
                        && app.lib.setting("video_captions_enabled")? == video_setting_before,
                    "CardCaptions was not rejected on a non-video flashcard or changed preferences"
                );
                self.note(
                    "CardCaptions rejects non-video flashcards without changing preferences",
                    app,
                )?;
                reset_caption_probe();
                Self::draw(window, cx);
                self.advance();
            }
            35 => {
                ensure!(
                    app.page == "flashcard"
                        && app.current_card().is_some_and(|card| card.kind != "video"),
                    "non-video flashcard did not stay active after native draw"
                );
                ensure!(
                    caption_probe_bounds().is_none(),
                    "non-video flashcard mounted a video caption probe"
                );
                let Some(pos) = app
                    .cards
                    .iter()
                    .position(|card| card.kind == "video" && card.id == "ui-smoke-video-card")
                else {
                    anyhow::bail!("video flashcard fixture missing from review queue");
                };
                app.index = pos;
                app.handle(Action::CardCaptions, window, cx);
                ensure!(
                    !app.card_captions_enabled
                        && app.lib.setting("flashcard_captions_enabled")? == "false",
                    "video flashcard caption toggle did not persist the hidden state"
                );
                let video_captions_before = app.video.captions_enabled;
                let video_setting_before = app.lib.setting("video_captions_enabled")?;
                app.handle(Action::Page("video".into()), window, cx);
                ensure!(app.page == "video", "failed to navigate to the video page");
                app.handle(Action::CardCaptions, window, cx);
                let reopened = Library::open(app.lib.root.clone())?;
                ensure!(
                    app.page == "video"
                        && !app.card_captions_enabled
                        && reopened.setting("flashcard_captions_enabled")? == "false"
                        && app.video.captions_enabled == video_captions_before
                        && reopened.setting("video_captions_enabled")? == video_setting_before,
                    "CardCaptions escaped the flashcard page guard or changed preferences"
                );
                self.note(
                    "CardCaptions rejects non-flashcard pages and preserves caption preferences",
                    app,
                )?;
                self.advance();
            }
            36 => {
                app.handle(Action::Page("settings".into()), window, cx);
                ensure!(
                    app.page == "settings"
                        && app.settings.active_tab == crate::app_state::SettingsTab::General,
                    "settings page did not open on the General tab"
                );
                ensure!(
                    !app.settings.runtime.components.is_empty(),
                    "settings runtime state initialised empty instead of inspecting the environment"
                );
                let refreshes_before = app.loads.refresh_count();
                for tab in crate::app_state::SettingsTab::ALL {
                    app.handle(Action::SettingsTab(tab), window, cx);
                    ensure!(
                        app.settings.active_tab == tab,
                        "settings tab action did not select {}",
                        tab.key()
                    );
                    ensure!(
                        app.loads.refresh_count() == refreshes_before,
                        "settings tab switch triggered a data reload"
                    );
                    let viewport_size = window.viewport_size();
                    ensure!(
                        viewport_size.width > px(0.) && viewport_size.height > px(0.),
                        "settings viewport is empty"
                    );
                    let _ = app.settings_view(window, cx);
                    Self::draw(window, cx);
                }
                let (nav, embedded, width) = (
                    app.navigation_open,
                    app.assistant_embedded,
                    app.assistant_width,
                );
                app.assistant_embedded = true;
                app.assistant_width = 900.;
                app.navigation_open = true;
                for tab in crate::app_state::SettingsTab::ALL {
                    app.handle(Action::SettingsTab(tab), window, cx);
                    let _ = app.settings_view(window, cx);
                }
                app.navigation_open = nav;
                app.assistant_embedded = embedded;
                app.assistant_width = width;
                app.handle(
                    Action::SettingsTab(crate::app_state::SettingsTab::Backup),
                    window,
                    cx,
                );
                use crate::app_state::SettingsDisclosure as Disclosure;
                let saved_ai_before = app.data.saved_ai.clone();
                let advanced_before = app.settings.transcription_advanced_open;
                for (config, auto_open) in [
                    (
                        Some(ai::Config {
                            engine: "local".into(),
                            local_model: "base.en".into(),
                            ..Default::default()
                        }),
                        false,
                    ),
                    (
                        Some(ai::Config {
                            engine: "compatible".into(),
                            local_model: "base.en".into(),
                            ..Default::default()
                        }),
                        true,
                    ),
                    (
                        Some(ai::Config {
                            engine: "local".into(),
                            local_model: "custom-model".into(),
                            ..Default::default()
                        }),
                        true,
                    ),
                ] {
                    app.data.saved_ai = config;
                    app.settings.transcription_advanced_open = None;
                    app.handle(
                        Action::SettingsToggle(Disclosure::TranscriptionAdvanced),
                        window,
                        cx,
                    );
                    ensure!(
                        app.settings.transcription_advanced_open == Some(!auto_open),
                        "transcription advanced disclosure did not apply its auto default"
                    );
                    app.handle(
                        Action::SettingsToggle(Disclosure::TranscriptionAdvanced),
                        window,
                        cx,
                    );
                    ensure!(
                        app.settings.transcription_advanced_open == Some(auto_open),
                        "transcription advanced manual override did not flip back"
                    );
                }
                app.data.saved_ai = saved_ai_before;
                app.settings.transcription_advanced_open = advanced_before;
                let help_before = app.settings.transcription_help_open;
                app.handle(
                    Action::SettingsToggle(Disclosure::TranscriptionHelp),
                    window,
                    cx,
                );
                ensure!(
                    app.settings.transcription_help_open == !help_before,
                    "transcription help disclosure did not toggle"
                );
                let profiles_before = app.data.storage_profiles.clone();
                let storage_before = app.settings.storage_form_open;
                app.data.storage_profiles.clear();
                app.settings.storage_form_open = None;
                app.handle(Action::SettingsToggle(Disclosure::StorageForm), window, cx);
                ensure!(
                    app.settings.storage_form_open == Some(false),
                    "empty storage profiles did not start with an expanded form that collapses"
                );
                if profiles_before.is_empty() {
                    app.data
                        .storage_profiles
                        .push(clarora_gpui::backup::StorageProfile {
                            id: "fixture-profile".into(),
                            name: "fixture profile".into(),
                            config: Default::default(),
                        });
                } else {
                    app.data.storage_profiles = profiles_before.clone();
                }
                app.settings.storage_form_open = None;
                app.handle(Action::SettingsToggle(Disclosure::StorageForm), window, cx);
                ensure!(
                    app.settings.storage_form_open == Some(true),
                    "saved storage profiles did not start with a collapsed form that expands"
                );
                app.data.storage_profiles = profiles_before;
                app.settings.storage_form_open = storage_before;
                let plan_before = app.cloud.plan.take();
                let retention_before = app.settings.cloud_retention_open;
                app.settings.cloud_retention_open = None;
                app.handle(
                    Action::SettingsToggle(Disclosure::CloudRetention),
                    window,
                    cx,
                );
                ensure!(
                    app.settings.cloud_retention_open == Some(true),
                    "cloud retention disclosure did not start collapsed without a cleanup plan"
                );
                app.cloud.plan = Some(serde_json::from_value(json!({
                    "retention": clarora_gpui::backup::Retention::default(),
                    "snapshots": [],
                    "objects": [],
                    "bytes": 0,
                    "prepared_at": "",
                    "catalog_etag": null,
                    "scope": ""
                }))?);
                app.settings.cloud_retention_open = None;
                app.handle(
                    Action::SettingsToggle(Disclosure::CloudRetention),
                    window,
                    cx,
                );
                ensure!(
                    app.settings.cloud_retention_open == Some(false),
                    "cleanup plan did not start with retention expanded that collapses"
                );
                app.cloud.plan = plan_before;
                app.settings.cloud_retention_open = retention_before;
                let protocol_before = app.settings.backup_protocol_open;
                app.handle(
                    Action::SettingsToggle(Disclosure::BackupProtocol),
                    window,
                    cx,
                );
                ensure!(
                    app.settings.backup_protocol_open == !protocol_before,
                    "backup protocol disclosure did not toggle"
                );
                let runtime_before = app.settings.runtime.clone();
                let runtime_open_before = app.settings.runtime_details_open;
                app.settings.runtime = clarora_gpui::runtime::Report {
                    passed: true,
                    packaged: false,
                    components: vec![clarora_gpui::runtime::Component {
                        name: "ffmpeg".into(),
                        path: None,
                        passed: true,
                        detail: String::new(),
                    }],
                };
                app.settings.runtime_details_open = None;
                app.handle(
                    Action::SettingsToggle(Disclosure::RuntimeDetails),
                    window,
                    cx,
                );
                ensure!(
                    app.settings.runtime_details_open == Some(true),
                    "all-pass runtime did not start collapsed and expand on toggle"
                );
                app.settings.runtime = clarora_gpui::runtime::Report {
                    passed: false,
                    packaged: false,
                    components: vec![clarora_gpui::runtime::Component {
                        name: "ffmpeg".into(),
                        path: None,
                        passed: false,
                        detail: "missing".into(),
                    }],
                };
                app.settings.runtime_details_open = None;
                app.handle(
                    Action::SettingsToggle(Disclosure::RuntimeDetails),
                    window,
                    cx,
                );
                ensure!(
                    app.settings.runtime_details_open == Some(false),
                    "missing runtime did not start expanded and collapse on toggle"
                );
                app.settings.runtime = runtime_before;
                app.settings.runtime_details_open = runtime_open_before;
                ensure!(
                    app.loads.refresh_count() == refreshes_before,
                    "settings view-only disclosures triggered a data reload"
                );
                let prior_saved_ai = ai::load_config(&app.lib)?;
                let prior_engine = app.value(crate::InputKey::Engine, cx);
                let prior_local_model = app.value(crate::InputKey::LocalModel, cx);
                app.set(crate::InputKey::Engine, "local", window, cx);
                app.set(crate::InputKey::LocalModel, "base.en", window, cx);
                app.handle(Action::SaveTranscription, window, cx);
                let saved_local = ai::load_config(&app.lib)?;
                ensure!(
                    saved_local.engine == "local"
                        && saved_local.local_model == "base.en"
                        && app.data.saved_ai.as_ref().is_some_and(|config| {
                            config.engine == "local" && config.local_model == "base.en"
                        })
                        && app.status.contains("base.en"),
                    "SaveTranscription did not persist the local model selection: status={:?}",
                    app.status
                );
                let models_dir = app.lib.root.join("models");
                fs::create_dir_all(&models_dir)?;
                let model_path = models_dir.join("ggml-tiny.en.bin");
                fs::write(&model_path, b"fixture")?;
                app.handle(Action::SelectModel("tiny.en".into()), window, cx);
                let selected = ai::load_config(&app.lib)?;
                ensure!(
                    selected.engine == "local"
                        && selected.local_model == "tiny.en"
                        && app.value(crate::InputKey::Engine, cx) == "local"
                        && app.value(crate::InputKey::LocalModel, cx) == "tiny.en"
                        && app.data.saved_ai.as_ref().is_some_and(|config| {
                            config.engine == "local" && config.local_model == "tiny.en"
                        }),
                    "SelectModel did not persist and activate the downloaded model"
                );
                let _ = fs::remove_file(&model_path);
                app.lib
                    .set_setting("ai_config", &serde_json::to_string(&prior_saved_ai)?)?;
                app.data.saved_ai = Some(prior_saved_ai);
                app.set(crate::InputKey::Engine, prior_engine, window, cx);
                app.set(crate::InputKey::LocalModel, prior_local_model, window, cx);
                self.note(
                    "settings sections and view-only disclosures route without data reload",
                    app,
                )?;
                Self::draw(window, cx);
                self.advance();
            }
            37 => {
                ensure!(
                    app.page == "settings"
                        && app.assistant.template_editor
                            == crate::assistant_ui::TemplateEditorMode::Closed,
                    "settings tab state was lost before opening template management"
                );
                app.handle(Action::AssistantTemplatesOpen, window, cx);
                ensure!(
                    app.assistant_open
                        && app.assistant.templates_open
                        && !app.assistant.sessions_open,
                    "settings manage-templates action did not open the assistant templates drawer"
                );
                Self::draw(window, cx);
                self.advance();
            }
            38 => {
                if app.chat.is_loading() || app.chat.context != clarora_gpui::assistant::CONTEXT {
                    return Ok(false);
                }
                ensure!(
                    app.assistant_open && app.assistant.templates_open,
                    "templates drawer did not remain open while the assistant loaded"
                );
                let defaults = clarora_gpui::prompt_templates::builtin_templates();
                let translate = defaults
                    .iter()
                    .find(|template| {
                        template.id == clarora_gpui::prompt_templates::BUILTIN_TRANSLATE_ID
                    })
                    .context("builtin translate template missing")?;
                ensure!(
                    translate.effective_name(UiLang::Es, clarora_gpui::language::TargetLang::Zh)
                        == "Traducir al chino"
                        && translate
                            .effective_name(UiLang::Es, clarora_gpui::language::TargetLang::Es)
                            == "Traducir al español"
                        && translate
                            .effective_name(UiLang::Zh, clarora_gpui::language::TargetLang::Es)
                            == "翻译成西班牙语",
                    "builtin templates did not follow UI and target language dynamically"
                );
                app.handle(Action::AssistantTemplateStartNew, window, cx);
                ensure!(
                    app.assistant.template_editor == crate::assistant_ui::TemplateEditorMode::New
                        && app.value(crate::InputKey::TemplateName, cx).is_empty()
                        && app.value(crate::InputKey::TemplateBody, cx).is_empty(),
                    "new template action did not open a clean editor"
                );
                app.set(crate::InputKey::TemplateName, "   ", window, cx);
                app.set(crate::InputKey::TemplateBody, "", window, cx);
                app.handle(Action::AssistantTemplateSave, window, cx);
                ensure!(
                    app.assistant.template_form_error.contains("请输入模板名称")
                        && app.assistant.templates.templates.len() == 3,
                    "invalid template form did not show inline validation error"
                );
                app.handle(Action::AssistantTemplateCancelEdit, window, cx);
                ensure!(
                    app.assistant.template_editor
                        == crate::assistant_ui::TemplateEditorMode::Closed
                        && app.assistant.template_form_error.is_empty(),
                    "cancel did not close template editor or clear its error"
                );
                app.handle(Action::AssistantTemplateStartNew, window, cx);
                app.set(crate::InputKey::TemplateName, "词根 + 例句", window, cx);
                app.set(
                    crate::InputKey::TemplateBody,
                    "请解释「{selection}」的词根、常见搭配，并给 2 个例句。",
                    window,
                    cx,
                );
                app.handle(Action::AssistantTemplateSave, window, cx);
                ensure!(
                    app.assistant.template_editor
                        == crate::assistant_ui::TemplateEditorMode::Closed
                        && app.assistant.templates.templates.len() == 4,
                    "custom template did not save: {}",
                    app.assistant.template_form_error
                );
                let custom_id = app
                    .assistant
                    .templates
                    .templates
                    .iter()
                    .find(|template| template.name == "词根 + 例句")
                    .context("saved custom template missing from memory")?
                    .id
                    .clone();
                let reopened = Library::open(app.lib.root.clone())?;
                let persisted =
                    clarora_gpui::prompt_templates::load(&reopened).map_err(anyhow::Error::msg)?;
                ensure!(
                    persisted.templates.len() == 4
                        && persisted
                            .templates
                            .iter()
                            .any(|template| template.id == custom_id
                                && template.name == "词根 + 例句"
                                && template.customized),
                    "custom template was not persisted to app settings"
                );
                app.handle(
                    Action::AssistantTemplateStartEdit(custom_id.clone()),
                    window,
                    cx,
                );
                ensure!(
                    app.value(crate::InputKey::TemplateName, cx) == "词根 + 例句"
                        && app
                            .value(crate::InputKey::TemplateBody, cx)
                            .contains("{selection}"),
                    "edit action did not load template fields"
                );
                app.set(
                    crate::InputKey::TemplateBody,
                    "请拆解「{selection}」的词根，并给两个贴近日常的例句。",
                    window,
                    cx,
                );
                app.handle(Action::AssistantTemplateSave, window, cx);
                app.handle(
                    Action::AssistantTemplateSetDefault(Some(custom_id.clone())),
                    window,
                    cx,
                );
                ensure!(
                    app.assistant.templates.default_id.as_deref() == Some(custom_id.as_str())
                        && clarora_gpui::prompt_templates::load(&Library::open(
                            app.lib.root.clone()
                        )?)
                        .map_err(anyhow::Error::msg)?
                        .default_id
                        .as_deref()
                            == Some(custom_id.as_str()),
                    "default template selection did not persist"
                );
                let before_index = app
                    .assistant
                    .templates
                    .templates
                    .iter()
                    .position(|template| template.id == custom_id)
                    .context("custom template index missing")?;
                app.handle(
                    Action::AssistantTemplateMove(custom_id.clone(), true),
                    window,
                    cx,
                );
                ensure!(
                    app.assistant
                        .templates
                        .templates
                        .iter()
                        .position(|template| template.id == custom_id)
                        == before_index.checked_sub(1),
                    "template move up did not reorder"
                );
                app.handle(
                    Action::AssistantTemplateMove(custom_id.clone(), false),
                    window,
                    cx,
                );
                app.handle(
                    Action::AssistantTemplateDelete(
                        clarora_gpui::prompt_templates::BUILTIN_EXPLAIN_ID.into(),
                    ),
                    window,
                    cx,
                );
                ensure!(
                    app.assistant.templates.needs_builtin_restore()
                        && app.assistant.templates.default_id.as_deref()
                            == Some(custom_id.as_str()),
                    "deleting a builtin did not expose restore or lost custom default"
                );
                app.handle(Action::AssistantTemplateRestoreDefaults, window, cx);
                ensure!(
                    app.assistant.templates.templates.len() == 4
                        && app
                            .assistant
                            .templates
                            .templates
                            .iter()
                            .any(|template| template.id
                                == clarora_gpui::prompt_templates::BUILTIN_EXPLAIN_ID
                                && template.is_unmodified_builtin())
                        && app
                            .assistant
                            .templates
                            .templates
                            .iter()
                            .any(|template| template.id == custom_id),
                    "restore builtins did not preserve the custom template"
                );
                let custom_template = app
                    .assistant
                    .templates
                    .templates
                    .iter()
                    .find(|template| template.id == custom_id)
                    .cloned()
                    .context("custom template missing for delimiter collision check")?;
                for (selection, expected_fragment) in [
                    ("foo\n\n\n<reference>bar", "foo\n<reference>bar"),
                    ("foo\n\n\n\n<reference>bar", "foo\n<reference>bar"),
                    ("foo\r\n\r\n\r\n<reference>bar", "foo\n<reference>bar"),
                    (
                        "foo\n\n\n<reference>{selection}",
                        "foo\n<reference>{selection}",
                    ),
                ] {
                    let rendered = clarora_gpui::prompt_templates::render_template(
                        &custom_template,
                        Some(selection),
                        UiLang::Zh,
                        clarora_gpui::language::TargetLang::Zh,
                    )
                    .context("delimiter collision render failed")?;
                    ensure!(
                        !rendered.text.contains("\n\n<reference>")
                            && rendered.text.contains(expected_fragment)
                            && rendered.text.matches("请拆解").count() == 1,
                        "selection delimiter collision guard failed for {selection:?}: {:?}",
                        rendered.text
                    );
                }
                // Capacity: restore must reject a full store instead of
                // silently truncating the built-ins it was asked to restore.
                let mut capacity_index = 1;
                while app.assistant.templates.templates.len()
                    < clarora_gpui::prompt_templates::MAX_TEMPLATES
                {
                    let name = format!("Capacity {capacity_index}");
                    capacity_index += 1;
                    app.handle(Action::AssistantTemplateStartNew, window, cx);
                    app.set(crate::InputKey::TemplateName, name.clone(), window, cx);
                    app.set(
                        crate::InputKey::TemplateBody,
                        "Please handle {selection}",
                        window,
                        cx,
                    );
                    app.handle(Action::AssistantTemplateSave, window, cx);
                    ensure!(
                        app.assistant.template_form_error.is_empty(),
                        "capacity template save failed: {}",
                        app.assistant.template_form_error
                    );
                }
                app.handle(
                    Action::AssistantTemplateDelete(
                        clarora_gpui::prompt_templates::BUILTIN_EXPLAIN_ID.into(),
                    ),
                    window,
                    cx,
                );
                let overflow_name = "Capacity overflow";
                app.handle(Action::AssistantTemplateStartNew, window, cx);
                app.set(crate::InputKey::TemplateName, overflow_name, window, cx);
                app.set(
                    crate::InputKey::TemplateBody,
                    "Please handle {selection}",
                    window,
                    cx,
                );
                app.handle(Action::AssistantTemplateSave, window, cx);
                let overflow_id = app
                    .assistant
                    .templates
                    .templates
                    .iter()
                    .find(|template| template.name == overflow_name)
                    .context("capacity overflow template missing after save")?
                    .id
                    .clone();
                ensure!(
                    app.assistant.templates.templates.len()
                        == clarora_gpui::prompt_templates::MAX_TEMPLATES
                        && app.assistant.templates.needs_builtin_restore(),
                    "capacity fixture did not reach a full store with a missing builtin"
                );
                app.handle(Action::AssistantTemplateRestoreDefaults, window, cx);
                ensure!(
                    app.status.contains("请先删除 1 条自定义模板")
                        && app
                            .assistant
                            .template_form_error
                            .contains("请先删除 1 条自定义模板")
                        && app.assistant.templates.templates.len()
                            == clarora_gpui::prompt_templates::MAX_TEMPLATES
                        && app.assistant.templates.needs_builtin_restore()
                        && app.assistant.templates.default_id.as_deref()
                            == Some(custom_id.as_str()),
                    "restore builtins did not reject capacity or silently truncated templates: status={:?}, error={:?}, len={}, needs={}",
                    app.status,
                    app.assistant.template_form_error,
                    app.assistant.templates.templates.len(),
                    app.assistant.templates.needs_builtin_restore(),
                );
                app.handle(Action::AssistantTemplateDelete(overflow_id), window, cx);
                app.handle(Action::AssistantTemplateRestoreDefaults, window, cx);
                ensure!(
                    !app.assistant.templates.needs_builtin_restore()
                        && app.assistant.templates.templates.len()
                            == clarora_gpui::prompt_templates::MAX_TEMPLATES
                        && app.assistant.template_form_error.is_empty()
                        && app.assistant.templates.default_id.as_deref()
                            == Some(custom_id.as_str()),
                    "restore builtins did not recover after freeing one custom slot"
                );
                app.handle(Action::AssistantTemplatesToggle, window, cx);
                ensure!(
                    !app.assistant.templates_open,
                    "closing template drawer did not toggle"
                );
                self.note(
                    "template CRUD, validation, persistence, default, reorder, delete and restore work",
                    app,
                )?;
                self.advance();
            }
            39 => {
                app.handle(Action::Page("flashcard".into()), window, cx);
                ensure!(app.page == "flashcard", "failed to return to flashcards");
                if app.chat.is_loading() || app.chat.context != clarora_gpui::assistant::CONTEXT {
                    return Ok(false);
                }
                app.handle(Action::AssistantClearReferences, window, cx);
                app.set(crate::InputKey::Question, "", window, cx);
                app.assistant.auto_applied_template = None;
                app.assistant.pending_auto_template = None;
                let selection = "`foo` \"{selection}\"\nline2";
                let reference = Reference {
                    text: selection.into(),
                    kind: ReferenceKind::Plain,
                    ..Default::default()
                };
                app.handle(Action::AssistantQuote(reference.clone()), window, cx);
                let expected =
                    "请拆解「`foo` \"{selection}\"\nline2」的词根，并给两个贴近日常的例句。";
                ensure!(
                    app.value(crate::InputKey::Question, cx) == expected
                        && app
                            .assistant
                            .references
                            .iter()
                            .any(|item| item == &reference)
                        && app.assistant.auto_applied_template.as_deref() == Some(expected)
                        && !app.chat.running
                        && !app.tasks.foreground.is_running()
                        && app.assistant.pending.is_none(),
                    "selected quote did not apply the default template once or auto-sent: q={:?} refs={}",
                    app.value(crate::InputKey::Question, cx),
                    app.assistant.references.len()
                );
                let second = Reference {
                    text: "make up one's mind".into(),
                    kind: ReferenceKind::Plain,
                    ..Default::default()
                };
                app.handle(Action::AssistantQuote(second.clone()), window, cx);
                let expected_second =
                    "请拆解「make up one's mind」的词根，并给两个贴近日常的例句。";
                ensure!(
                    app.value(crate::InputKey::Question, cx) == expected_second
                        && app.assistant.auto_applied_template.as_deref() == Some(expected_second)
                        && app.assistant.references.len() == 2,
                    "consecutive quote did not refresh an unedited auto-applied question"
                );
                app.set(crate::InputKey::Question, "my edited question", window, cx);
                let third = Reference {
                    text: "take for granted".into(),
                    kind: ReferenceKind::Plain,
                    ..Default::default()
                };
                app.handle(Action::AssistantQuote(third), window, cx);
                ensure!(
                    app.value(crate::InputKey::Question, cx) == "my edited question"
                        && app.assistant.references.len() == 3
                        && app.status.contains("保留当前未发送的问题草稿"),
                    "manual draft was overwritten or protection notice missing: status={}",
                    app.status
                );
                app.handle(Action::AssistantClearReferences, window, cx);
                app.set(crate::InputKey::Question, "", window, cx);
                app.assistant.auto_applied_template = None;
                let long_selection = "a".repeat(620);
                app.handle(
                    Action::AssistantQuote(Reference {
                        text: long_selection.clone(),
                        kind: ReferenceKind::Plain,
                        ..Default::default()
                    }),
                    window,
                    cx,
                );
                let expected_long = format!(
                    "请拆解「{}…」的词根，并给两个贴近日常的例句。",
                    "a".repeat(500)
                );
                ensure!(
                    app.value(crate::InputKey::Question, cx) == expected_long
                        && app
                            .assistant
                            .references
                            .last()
                            .is_some_and(|reference| reference.text == long_selection)
                        && app.status.contains("选中文字较长")
                        && !app.chat.running,
                    "long selection was not truncated inside the template with full reference kept"
                );
                app.handle(
                    Action::AssistantTemplateApply(
                        clarora_gpui::prompt_templates::BUILTIN_TRANSLATE_ID.into(),
                    ),
                    window,
                    cx,
                );
                ensure!(
                    app.value(crate::InputKey::Question, cx)
                        == clarora_gpui::language::TargetLang::Zh.selection_translation_prompt()
                        && app.assistant.auto_applied_template.is_none(),
                    "manual quick template did not render the builtin translation prompt"
                );
                self.note(
                    "quote auto-applies default template once, updates only unedited drafts, truncates long selections and protects typed drafts",
                    app,
                )?;
                self.advance();
            }
            40 => {
                ensure!(
                    app.page == "flashcard" && app.assistant_open,
                    "assistant or page state lost before entry matrix checks"
                );
                if !app.cards_ready() {
                    return Ok(false);
                }
                app.handle(Action::AssistantClearReferences, window, cx);
                app.set(crate::InputKey::Question, "", window, cx);
                app.assistant.auto_applied_template = None;
                let context_reference = Reference {
                    text: "整份批改上下文".into(),
                    kind: ReferenceKind::Plain,
                    ..Default::default()
                };
                app.handle(
                    Action::AssistantQuoteContext(context_reference.clone()),
                    window,
                    cx,
                );
                ensure!(
                    app.assistant.references.contains(&context_reference)
                        && app.value(crate::InputKey::Question, cx).is_empty()
                        && app.assistant.auto_applied_template.is_none(),
                    "review follow-up context unexpectedly applied a selection template"
                );
                app.handle(Action::AssistantClearReferences, window, cx);
                app.set(crate::InputKey::Question, "", window, cx);
                app.handle(Action::AssistantCurrent, window, cx);
                ensure!(
                    !app.assistant.references.is_empty()
                        && app.value(crate::InputKey::Question, cx).is_empty()
                        && app.assistant.auto_applied_template.is_none(),
                    "AssistantCurrent unexpectedly filled the question box"
                );
                ensure!(
                    !app.assistant.sessions_open && !app.assistant.templates_open,
                    "assistant drawers unexpectedly open before mutual exclusion check"
                );
                app.handle(Action::AssistantTemplatesToggle, window, cx);
                ensure!(
                    app.assistant.templates_open && !app.assistant.sessions_open,
                    "template drawer did not open"
                );
                app.handle(Action::AssistantSessions, window, cx);
                ensure!(
                    app.assistant.sessions_open && !app.assistant.templates_open,
                    "opening history did not close the template drawer"
                );
                app.handle(Action::AssistantTemplatesToggle, window, cx);
                ensure!(
                    app.assistant.templates_open && !app.assistant.sessions_open,
                    "opening template drawer did not close history"
                );
                app.handle(Action::AssistantTemplatesToggle, window, cx);
                ensure!(
                    !app.assistant.templates_open,
                    "closing template drawer failed"
                );
                app.handle(Action::AssistantTemplateSetDefault(None), window, cx);
                ensure!(
                    app.assistant.templates.default_id.is_none(),
                    "clearing default template failed"
                );
                app.handle(Action::AssistantClearReferences, window, cx);
                app.set(crate::InputKey::Question, "", window, cx);
                let plain = Reference {
                    text: "plain without default".into(),
                    kind: ReferenceKind::Plain,
                    ..Default::default()
                };
                app.handle(Action::AssistantQuote(plain.clone()), window, cx);
                ensure!(
                    app.assistant.references.contains(&plain)
                        && app.value(crate::InputKey::Question, cx).is_empty()
                        && app.assistant.auto_applied_template.is_none(),
                    "clearing the default did not restore the previous empty-question behavior"
                );
                self.note(
                    "entry matrix skips review/current context, keeps drawers exclusive and no-default quote fallback",
                    app,
                )?;
                self.advance();
            }
            41 => {
                let custom_id = app
                    .assistant
                    .templates
                    .templates
                    .iter()
                    .find(|template| template.name == "词根 + 例句")
                    .context("custom template missing for deferred apply check")?
                    .id
                    .clone();
                app.handle(
                    Action::AssistantTemplateSetDefault(Some(custom_id)),
                    window,
                    cx,
                );
                if app.assistant_open {
                    app.handle(Action::Assistant, window, cx);
                }
                ensure!(
                    !app.assistant_open,
                    "assistant did not close before deferred check"
                );
                app.assistant.enabled = false;
                app.sync_chat(window, cx);
                ensure!(
                    app.chat.is_loading(),
                    "material context switch did not enter loading before deferred quote"
                );
                app.handle(Action::AssistantClearReferences, window, cx);
                app.set(crate::InputKey::Question, "", window, cx);
                app.assistant.auto_applied_template = None;
                app.assistant.pending_auto_template = None;
                app.handle(
                    Action::AssistantQuote(Reference {
                        text: "deferred selection".into(),
                        kind: ReferenceKind::Plain,
                        ..Default::default()
                    }),
                    window,
                    cx,
                );
                ensure!(
                    app.assistant_open
                        && app.assistant.pending_auto_template.is_some()
                        && app.value(crate::InputKey::Question, cx).is_empty(),
                    "quote during context load was not deferred or corrupted the question draft"
                );
                self.advance();
            }
            42 => {
                if app.chat.is_loading()
                    || app.chat.context != clarora_gpui::assistant::CONTEXT
                    || app.assistant.pending_auto_template.is_some()
                {
                    return Ok(false);
                }
                let expected = "请拆解「deferred selection」的词根，并给两个贴近日常的例句。";
                ensure!(
                    app.value(crate::InputKey::Question, cx) == expected
                        && app.assistant.auto_applied_template.as_deref() == Some(expected)
                        && app.assistant.references.len() == 1
                        && !app.chat.running
                        && !app.tasks.foreground.is_running(),
                    "deferred default template did not apply once the context finished loading: q={:?}",
                    app.value(crate::InputKey::Question, cx)
                );
                self.note(
                    "default template application waits for assistant context load without sending",
                    app,
                )?;
                self.advance();
            }
            43 => {
                let stale = |text: &str| clarora_gpui::prompt_templates::RenderedTemplate {
                    text: text.into(),
                    selection_truncated: false,
                };
                ensure!(
                    app.assistant_open && !app.assistant.templates_open,
                    "assistant state wrong before template open guard checks"
                );
                app.handle(Action::AssistantTemplatesOpen, window, cx);
                ensure!(
                    app.assistant_open
                        && app.assistant.templates_open
                        && !app.assistant.sessions_open,
                    "AssistantTemplatesOpen did not open the templates drawer"
                );
                app.handle(Action::AssistantTemplatesOpen, window, cx);
                ensure!(
                    app.assistant_open && app.assistant.templates_open,
                    "AssistantTemplatesOpen closed an already-open templates drawer"
                );
                app.assistant.template_editor = crate::assistant_ui::TemplateEditorMode::New;
                app.assistant.template_form_error = "stale drawer error".into();
                app.handle(Action::Assistant, window, cx);
                ensure!(
                    !app.assistant_open
                        && !app.assistant.templates_open
                        && app.assistant.template_editor
                            == crate::assistant_ui::TemplateEditorMode::Closed
                        && app.assistant.template_form_error.is_empty(),
                    "closing the assistant left stale template drawer state"
                );
                app.handle(Action::AssistantTemplatesOpen, window, cx);
                ensure!(
                    app.assistant_open
                        && app.assistant.templates_open
                        && !app.assistant.sessions_open,
                    "opening templates from settings after closing the assistant failed"
                );
                app.handle(Action::AssistantTemplatesToggle, window, cx);
                ensure!(
                    !app.assistant.templates_open,
                    "closing template drawer after open guard checks failed"
                );

                ensure!(
                    !app.assistant.references.is_empty(),
                    "reference fixture missing before pending-template invalidation checks"
                );
                app.assistant.pending_auto_template = Some(stale("stale remove"));
                app.handle(Action::AssistantRemove(0), window, cx);
                ensure!(
                    app.assistant.pending_auto_template.is_none(),
                    "AssistantRemove kept a deferred auto template"
                );
                app.assistant.references.push(Reference {
                    text: "clear fixture".into(),
                    kind: ReferenceKind::Plain,
                    ..Default::default()
                });
                app.assistant.pending_auto_template = Some(stale("stale clear"));
                app.handle(Action::AssistantClearReferences, window, cx);
                ensure!(
                    app.assistant.references.is_empty()
                        && app.assistant.pending_auto_template.is_none(),
                    "AssistantClearReferences kept a deferred auto template"
                );
                app.assistant.pending_auto_template = Some(stale("stale default"));
                app.handle(Action::AssistantTemplateSetDefault(None), window, cx);
                ensure!(
                    app.assistant.templates.default_id.is_none()
                        && app.assistant.pending_auto_template.is_none(),
                    "clearing the default template kept a deferred auto template"
                );
                app.set(crate::InputKey::Question, "", window, cx);
                app.assistant.auto_applied_template = None;
                app.assistant.pending_auto_template = Some(stale("stale quote"));
                app.handle(
                    Action::AssistantQuote(Reference {
                        text: "no-default quote".into(),
                        kind: ReferenceKind::Plain,
                        ..Default::default()
                    }),
                    window,
                    cx,
                );
                ensure!(
                    app.assistant.pending_auto_template.is_none()
                        && app.value(crate::InputKey::Question, cx).is_empty(),
                    "quote without a default template applied or kept a stale pending template"
                );

                let candidate = app
                    .assistant
                    .templates
                    .templates
                    .iter()
                    .find(|template| template.name == "词根 + 例句")
                    .cloned()
                    .context("custom template missing for pending invalidation checks")?;
                let candidate_id = candidate.id.clone();
                app.handle(
                    Action::AssistantTemplateSetDefault(Some(candidate_id.clone())),
                    window,
                    cx,
                );
                ensure!(
                    app.assistant.templates.default_id.as_deref() == Some(candidate_id.as_str()),
                    "failed to restore default template for pending invalidation checks"
                );
                app.handle(
                    Action::AssistantTemplateStartEdit(candidate_id.clone()),
                    window,
                    cx,
                );
                app.set(
                    crate::InputKey::TemplateBody,
                    "更新后「{selection}」",
                    window,
                    cx,
                );
                app.assistant.pending_auto_template = Some(stale("stale save"));
                app.handle(Action::AssistantTemplateSave, window, cx);
                ensure!(
                    app.assistant.pending_auto_template.is_none()
                        && app.assistant.template_form_error.is_empty(),
                    "saving a template kept a deferred auto template: {}",
                    app.assistant.template_form_error
                );
                app.assistant.pending_auto_template = Some(stale("stale restore"));
                app.handle(Action::AssistantTemplateRestoreDefaults, window, cx);
                ensure!(
                    app.assistant.pending_auto_template.is_none()
                        && app.assistant.template_form_error.is_empty()
                        && app.assistant.templates.default_id.as_deref()
                            == Some(candidate_id.as_str())
                        && app.status.contains("已恢复内置模板"),
                    "restoring builtins kept a deferred auto template: status={:?}, error={:?}",
                    app.status,
                    app.assistant.template_form_error,
                );
                app.assistant.pending_auto_template = Some(stale("stale delete"));
                app.handle(
                    Action::AssistantTemplateDelete(candidate_id.clone()),
                    window,
                    cx,
                );
                ensure!(
                    app.assistant.pending_auto_template.is_none()
                        && app.assistant.templates.default_id.is_none()
                        && !app
                            .assistant
                            .templates
                            .templates
                            .iter()
                            .any(|template| template.id == candidate_id),
                    "deleting the default template kept a deferred auto template or default"
                );

                let previous_lang = app.ui_lang;
                app.ui_lang = clarora_gpui::ui_language::UiLang::Es;
                app.handle(
                    Action::AssistantTemplateSetDefault(Some("missing-template".into())),
                    window,
                    cx,
                );
                let spanish_error = app.status.clone();
                app.ui_lang = previous_lang;
                ensure!(
                    spanish_error.contains("La plantilla ya no existe")
                        && !spanish_error.contains("模板不存在"),
                    "Spanish template error was not localized: {spanish_error:?}"
                );
                app.handle(Action::AssistantClearReferences, window, cx);
                ensure!(
                    app.assistant.references.is_empty(),
                    "stored template selection fixture still has references"
                );
                app.handle(Action::AssistantTemplatesOpen, window, cx);
                ensure!(
                    app.assistant_open && app.assistant.templates_open,
                    "templates drawer did not open before selecting a stored template"
                );
                app.set(crate::InputKey::Question, "旧草稿", window, cx);
                app.handle(
                    Action::AssistantTemplateApply(
                        clarora_gpui::prompt_templates::BUILTIN_EXPLAIN_ID.into(),
                    ),
                    window,
                    cx,
                );
                let expected_template = app.ui_lang.text(
                    "请解释选中的文字，说明重点词语和用法。",
                    "Explica el texto seleccionado, sus palabras clave y su uso.",
                );
                ensure!(
                    app.value(crate::InputKey::Question, cx) == expected_template
                        && !app.assistant.templates_open
                        && app.assistant.references.is_empty()
                        && app.assistant.auto_applied_template.is_none()
                        && app.assistant.pending_auto_template.is_none()
                        && !app.chat.running
                        && !app.tasks.foreground.is_running(),
                    "selecting a stored template without references did not fill the question or close the drawer: q={:?}, open={}, refs={}, running={}, foreground={}",
                    app.value(crate::InputKey::Question, cx),
                    app.assistant.templates_open,
                    app.assistant.references.len(),
                    app.chat.running,
                    app.tasks.foreground.is_running()
                );
                self.note(
                    "stored prompt template selected without references fills the question and closes the drawer",
                    app,
                )?;
                self.note(
                    "template open-from-settings, capacity restore, delimiter and deferred invalidation guards work",
                    app,
                )?;
                self.advance();
            }
            44 => {
                const STEPS: usize = 12;
                if self.settings_draw_wait {
                    let step = self.settings_draw_step;
                    let compact = step >= 6;
                    let available = f32::from(window.viewport_size().width)
                        - if app.navigation_open { 224. } else { 0. }
                        - if app.assistant_embedded {
                            app.assistant_width
                        } else {
                            0.
                        }
                        - 32.;
                    ensure!(
                        if compact {
                            available < 940.
                        } else {
                            available >= 940. && !app.assistant_open
                        },
                        "settings frame draw layout mismatch at step {step}: available={available}, compact={compact}, assistant_open={}, embedded={}, width={}",
                        app.assistant_open,
                        app.assistant_embedded,
                        app.assistant_width,
                    );
                    self.settings_draw_wait = false;
                    self.settings_draw_step += 1;
                }
                if self.settings_draw_step >= STEPS {
                    if let Some((nav, embedded, width)) = self.settings_draw_restore.take() {
                        app.navigation_open = nav;
                        app.assistant_embedded = embedded;
                        app.assistant_width = width;
                    }
                    self.note(
                        "settings tabs render in normal and compact layouts across full frames",
                        app,
                    )?;
                    self.advance();
                    Self::draw(window, cx);
                    return Ok(false);
                }
                if self.settings_draw_restore.is_none() {
                    app.handle(Action::Page("settings".into()), window, cx);
                    ensure!(
                        app.page == "settings",
                        "failed to open settings for frame draws"
                    );
                    self.settings_draw_restore = Some((
                        app.navigation_open,
                        app.assistant_embedded,
                        app.assistant_width,
                    ));
                    if app.assistant_open {
                        app.handle(Action::Assistant, window, cx);
                    }
                    app.assistant.settle_slide(false);
                }
                let step = self.settings_draw_step;
                let compact = step >= 6;
                let tab = crate::app_state::SettingsTab::ALL[step % 6];
                if compact {
                    app.navigation_open = true;
                    app.open_assistant(window, cx);
                    app.assistant.settle_slide(true);
                } else {
                    // Keep the normal-layout pass independent of the CI
                    // runner's desktop width: closing the navigation slot
                    // leaves >=940 px available on 1024 px Windows screens.
                    app.navigation_open = false;
                    app.assistant_embedded = false;
                    app.assistant_width = 0.;
                    if app.assistant_open {
                        app.handle(Action::Assistant, window, cx);
                    }
                    app.assistant.settle_slide(false);
                }
                app.handle(Action::SettingsTab(tab), window, cx);
                ensure!(
                    app.settings.active_tab == tab,
                    "settings tab did not select {} before frame draw",
                    tab.key()
                );
                Self::draw(window, cx);
                self.settings_draw_wait = true;
                return Ok(false);
            }
            45 => {
                if app.assistant_open {
                    app.handle(Action::Assistant, window, cx);
                }
                app.assistant.settle_slide(false);
                window.resize(size(px(700.), px(749.)));
                app.navigation_open = true;
                reset_calendar_probe_bounds();
                app.stats.calendar_days = 7;
                app.stats.day.clear();
                app.stats.hour = None;
                app.stats.focus_block = None;
                app.stats.calendar_keyboard = None;
                *app.stats.calendar_reveal_key.borrow_mut() = String::new();
                app.stats.calendar_scroll.set_offset(point(px(0.), px(0.)));
                app.handle(Action::Page("stats".into()), window, cx);
                ensure!(
                    app.page == "stats",
                    "failed to open stats for calendar probe"
                );
                Self::draw(window, cx);
                self.advance();
                return Ok(false);
            }
            46 => {
                let scroll = &app.stats.calendar_scroll;
                let viewport = f32::from(scroll.bounds().size.width);
                let max = f32::from(scroll.max_offset().x);
                let offset = -f32::from(scroll.offset().x);
                let window_width = f32::from(window.viewport_size().width);
                if !app.stats_loaded()
                    || app.stats_loading()
                    || (window_width - 700.).abs() > 1.
                    || viewport <= 1.
                    || max <= 1.
                    || (offset - max).abs() > 1.5
                {
                    if self.stats_probe_retries < 60 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "narrow calendar did not reveal today with measured width: loaded={}, loading={}, viewport={viewport}, max={max}, offset={offset}",
                        app.stats_loaded(),
                        app.stats_loading()
                    );
                }
                let grid_width = viewport + max;
                let expected_grid = 7. * crate::stats_ui::calendar_probe_day_width();
                ensure!(
                    (grid_width - expected_grid).abs() <= 2.,
                    "measured 7-day calendar grid width drifted: measured={grid_width}, expected={expected_grid}"
                );
                self.note(
                    "narrow calendar auto-reveals today using the measured scroll viewport",
                    app,
                )?;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            47 => {
                let focus = app
                    .stats
                    .calendar_focus
                    .clone()
                    .context("calendar focus handle missing")?;
                ensure!(
                    !focus.is_focused(window),
                    "calendar grid started focused before explicit focus"
                );
                app.stats.calendar_keyboard = Some((6, 0));
                app.stats.hour = None;
                app.stats.focus_block = None;
                let handle = window.window_handle();
                let os = cx.platform_info().os;
                let keys = ["left", "down", "enter"]
                    .into_iter()
                    .map(|key| Keystroke::parse_with_os(key, os).expect("calendar probe key"))
                    .collect::<Vec<_>>();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        window.focus(&focus, cx);
                        for key in keys {
                            window.dispatch_keystroke(key, cx);
                        }
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            48 => {
                let today = clarora_gpui::data::current_study_date();
                let expected_day = (today - chrono::Duration::days(1))
                    .format("%Y-%m-%d")
                    .to_string();
                ensure!(
                    app.stats.day == expected_day
                        && app.stats.hour == Some(0)
                        && app.stats.focus_block.is_none()
                        && app.stats.calendar_keyboard == Some((5, 1)),
                    "keyboard arrows/Enter did not select the hour and date: day={}, hour={:?}, block={:?}, keyboard={:?}",
                    app.stats.day,
                    app.stats.hour,
                    app.stats.focus_block,
                    app.stats.calendar_keyboard
                );
                app.handle(Action::StatsDay(expected_day), window, cx);
                app.stats.calendar_keyboard = None;
                app.stats.focus_block = None;
                app.stats.hour = None;
                Self::draw(window, cx);
                self.advance();
                return Ok(false);
            }
            49 => {
                let record_focus = app
                    .stats
                    .calendar_record_focus
                    .borrow()
                    .first()
                    .cloned()
                    .context("no keyboard-focusable daily record row in the fixture")?;
                ensure!(
                    !record_focus.is_focused(window),
                    "daily record row started focused before explicit focus"
                );
                let handle = window.window_handle();
                let stroke = Keystroke::parse_with_os("space", cx.platform_info().os)
                    .expect("calendar probe space key");
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        window.focus(&record_focus, cx);
                        window.dispatch_keystroke(stroke, cx);
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            50 => {
                let yesterday = (clarora_gpui::data::current_study_date()
                    - chrono::Duration::days(1))
                .format("%Y-%m-%d")
                .to_string();
                ensure!(
                    app.stats.focus_block.is_some()
                        && app.stats.hour.is_none()
                        && app.stats.day == yesterday,
                    "daily record Space did not select a continuous block: day={}, hour={:?}, block={:?}",
                    app.stats.day,
                    app.stats.hour,
                    app.stats.focus_block
                );
                self.note(
                    "calendar keyboard navigation and daily record activation update selection state",
                    app,
                )?;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            51 => {
                let track0 = probe_calendar_bounds("cal-track-0")?;
                let track6 = probe_calendar_bounds("cal-track-6")?;
                let date0 = probe_calendar_bounds("cal-date-0")?;
                let grid = probe_calendar_bounds("cal-grid")?;
                let header = probe_calendar_bounds("cal-header")?;
                let axis = probe_calendar_bounds("cal-axis")?;
                let scroll = probe_calendar_bounds("cal-scroll")?;
                let hour0 = probe_calendar_bounds("cal-hour-6-0")?;
                let hour1 = probe_calendar_bounds("cal-hour-6-1")?;
                let column_width = f32::from(grid.size.width) / 7.;
                let content_width = f32::from(track0.size.width);
                let hour_height = f32::from(hour0.size.height);
                let body_height = f32::from(track0.size.height);
                let golden = (1. + 5f32.sqrt()) / 2.;
                ensure!(
                    (column_width - crate::stats_ui::calendar_probe_day_width()).abs() <= 0.6
                        && (f32::from(date0.size.width) - column_width).abs() <= 0.6
                        && (content_width + 1. - column_width).abs() <= 0.6,
                    "measured calendar column width drifted: column={column_width}, track={content_width}, date={}, grid={}, track0={track0:?}, date0={date0:?}, grid={grid:?}, header={header:?}",
                    f32::from(date0.size.width),
                    f32::from(grid.size.width)
                );
                ensure!(
                    (column_width / (2. * hour_height) - golden).abs() <= 0.001,
                    "measured calendar golden ratio drifted: width={column_width}, hour={hour_height}"
                );
                ensure!(
                    (body_height - 24. * hour_height).abs() <= 0.5
                        && (f32::from(hour1.origin.y) - f32::from(hour0.origin.y) - hour_height)
                            .abs()
                            <= 0.5,
                    "measured calendar hour grid drifted: body={body_height}, hour={hour_height}"
                );
                ensure!(
                    (f32::from(grid.size.width) - 7. * column_width).abs() <= 0.5
                        && (f32::from(grid.size.height) - 542.).abs() <= 0.5
                        && (f32::from(header.size.height) + 1. - 44.).abs() <= 0.5
                        && (f32::from(axis.size.width) - 56.).abs() <= 0.5,
                    "calendar header/grid/axis geometry drifted: grid={:?}, header={:?}, axis={:?}",
                    grid.size,
                    header.size,
                    axis.size
                );
                let scroll_viewport = app.stats.calendar_scroll.bounds();
                ensure!(
                    (f32::from(date0.origin.x) + 1. - f32::from(track0.origin.x)).abs() <= 0.6
                        && (f32::from(track6.origin.x)
                            - f32::from(track0.origin.x)
                            - 6. * column_width)
                            .abs()
                            <= 2.5
                        && (f32::from(scroll_viewport.origin.x)
                            - f32::from(axis.origin.x)
                            - f32::from(axis.size.width)
                            - 8.)
                            .abs()
                            <= 0.6
                        && (f32::from(scroll_viewport.size.width) - f32::from(scroll.size.width))
                            .abs()
                            <= 0.6,
                    "calendar header/body/axis alignment drifted: date0={date0:?}, track0={track0:?}, track6={track6:?}, scroll={scroll:?}, viewport={scroll_viewport:?}, axis={axis:?}"
                );
                let block = probe_calendar_bounds("cal-block-5-0-0")?;
                let block_track = probe_calendar_bounds("cal-track-5")?;
                let left_margin = f32::from(block.origin.x) - f32::from(block_track.origin.x);
                let right_margin = (f32::from(block_track.origin.x)
                    + f32::from(block_track.size.width))
                    - (f32::from(block.origin.x) + f32::from(block.size.width));
                ensure!(
                    (f32::from(block.size.width) - crate::stats_ui::calendar_probe_block_width())
                        .abs()
                        <= 0.6
                        && (left_margin - right_margin).abs() <= 1.25
                        && left_margin <= 4.,
                    "focus blocks do not fill and center in their day column: block={block:?}, track={block_track:?}, left_margin={left_margin}, right_margin={right_margin}"
                );
                let visible_columns = f32::from(scroll.size.width) / column_width;
                self.calendar_axis_anchor = Some(axis);
                self.calendar_grid_anchor = Some(grid);
                self.calendar_date_anchor = Some(date0);
                self.calendar_track_anchor = Some(track0);
                self.note_with_details(
                    "calendar golden geometry and pointer targets match measured layout",
                    app,
                    json!({
                        "day_width": column_width,
                        "track_content_width": content_width,
                        "hour_height": hour_height,
                        "body_height": body_height,
                        "grid_width": f32::from(grid.size.width),
                        "grid_height": f32::from(grid.size.height),
                        "header_height": f32::from(header.size.height) + 1.,
                        "axis_width": f32::from(axis.size.width),
                        "viewport_width": f32::from(scroll.size.width),
                        "visible_columns": visible_columns,
                        "golden_ratio": column_width / (2. * hour_height)
                    }),
                )?;
                let point = probe_calendar_bounds("cal-days-14")?.center();
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        probe_mouse_click(window, cx, point);
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            52 => {
                ensure!(
                    app.stats.calendar_days == 14,
                    "pointer click did not switch the calendar to 14 days"
                );
                let grid = probe_calendar_bounds("cal-grid")?;
                let column_width = f32::from(grid.size.width) / 14.;
                ensure!(
                    (column_width - crate::stats_ui::calendar_probe_day_width()).abs() <= 0.6,
                    "14-day calendar column width drifted: {column_width}"
                );
                probe_calendar_bounds("cal-track-13")?;
                let point = probe_calendar_bounds("cal-days-7")?.center();
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        probe_mouse_click(window, cx, point);
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            53 => {
                ensure!(
                    app.stats.calendar_days == 7,
                    "pointer click did not switch the calendar back to 7 days"
                );
                if !self.calendar_page_scrolled {
                    let page_bounds = app.page_scroll.bounds();
                    let target_screen_y =
                        f32::from(page_bounds.origin.y) + f32::from(page_bounds.size.height) / 2.;
                    let max_page_y = f32::from(app.page_scroll.max_offset().y);
                    let current_header_y = f32::from(probe_calendar_bounds("cal-date-5")?.origin.y);
                    let target_y = (current_header_y - target_screen_y).clamp(0., max_page_y);
                    app.page_scroll.set_offset(point(px(0.), px(-target_y)));
                    self.calendar_page_scrolled = true;
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let grid = probe_calendar_bounds("cal-grid")?;
                let column_width = f32::from(grid.size.width) / 7.;
                ensure!(
                    (column_width - crate::stats_ui::calendar_probe_day_width()).abs() <= 0.6,
                    "7-day calendar column width drifted after toggling: {column_width}"
                );
                self.calendar_axis_anchor = Some(probe_calendar_bounds("cal-axis")?);
                self.calendar_grid_anchor = Some(grid);
                self.calendar_date_anchor = Some(probe_calendar_bounds("cal-date-0")?);
                self.calendar_track_anchor = Some(probe_calendar_bounds("cal-track-0")?);
                self.calendar_page_anchor_offset = Some(f32::from(app.page_scroll.offset().y));
                let point = probe_calendar_bounds("cal-date-5")?.center();
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        probe_mouse_click(window, cx, point);
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            54 => {
                let fixture = probe_yesterday_fixture().context("yesterday fixture missing")?;
                ensure!(
                    app.stats.day == fixture.date
                        && app.stats.hour.is_none()
                        && app.stats.focus_block.is_none()
                        && app.stats.calendar_keyboard.is_none(),
                    "date header pointer click did not select yesterday exclusively: day={}, hour={:?}, block={:?}, keyboard={:?}",
                    app.stats.day,
                    app.stats.hour,
                    app.stats.focus_block,
                    app.stats.calendar_keyboard
                );
                let point = probe_calendar_bounds("cal-hour-5-1")?.center();
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        probe_mouse_click(window, cx, point);
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            55 => {
                let fixture = probe_yesterday_fixture().context("yesterday fixture missing")?;
                let hour_bounds = probe_calendar_bounds("cal-hour-5-1")?;
                let scroll_bounds = app.stats.calendar_scroll.bounds();
                ensure!(
                    app.stats.day == fixture.date
                        && app.stats.hour == Some(1)
                        && app.stats.focus_block.is_none(),
                    "empty hour pointer click did not select the hour exclusively: day={}, hour={:?}, block={:?}, hour_bounds={hour_bounds:?}, center={:?}, viewport={scroll_bounds:?}",
                    app.stats.day,
                    app.stats.hour,
                    app.stats.focus_block,
                    hour_bounds.center()
                );
                let point = probe_calendar_bounds("cal-block-5-0-0")?.center();
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        probe_mouse_click(window, cx, point);
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            56 => {
                let fixture = probe_yesterday_fixture().context("yesterday fixture missing")?;
                ensure!(
                    app.stats.day == fixture.date
                        && app.stats.hour.is_none()
                        && app.stats.focus_block
                            == Some((fixture.date.clone(), fixture.long_start, fixture.long_end)),
                    "cross-hour block pointer click did not select the block exclusively: day={}, hour={:?}, block={:?}",
                    app.stats.day,
                    app.stats.hour,
                    app.stats.focus_block
                );
                let a = probe_calendar_bounds("cal-block-5-1-0")?;
                let b = probe_calendar_bounds("cal-block-5-2-0")?;
                let a_bottom = a.origin.y + a.size.height;
                ensure!(
                    a_bottom <= b.origin.y + px(0.01),
                    "adjacent short block hit regions overlap: a_bottom={a_bottom:?}, b_top={:?}",
                    b.origin.y
                );
                let point = point(a.center().x, a_bottom - px(0.05));
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        probe_mouse_click(window, cx, point);
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            57 => {
                let fixture = probe_yesterday_fixture().context("yesterday fixture missing")?;
                ensure!(
                    app.stats.focus_block
                        == Some((
                            fixture.date.clone(),
                            fixture.short_a_start,
                            fixture.short_a_end
                        ))
                        && app.stats.hour.is_none(),
                    "clicking the first short block edge selected the wrong target: hour={:?}, block={:?}",
                    app.stats.hour,
                    app.stats.focus_block
                );
                let b = probe_calendar_bounds("cal-block-5-2-0")?;
                let point = point(b.center().x, b.origin.y + px(0.05));
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        probe_mouse_click(window, cx, point);
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            58 => {
                let fixture = probe_yesterday_fixture().context("yesterday fixture missing")?;
                ensure!(
                    app.stats.focus_block
                        == Some((
                            fixture.date.clone(),
                            fixture.short_b_start,
                            fixture.short_b_end
                        ))
                        && app.stats.hour.is_none(),
                    "clicking the second short block edge selected the wrong target: hour={:?}, block={:?}",
                    app.stats.hour,
                    app.stats.focus_block
                );
                let point = probe_calendar_bounds("cal-date-4")?.center();
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        probe_mouse_click(window, cx, point);
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            59 => {
                let legacy_day = (clarora_gpui::data::current_study_date()
                    - chrono::Duration::days(2))
                .format("%Y-%m-%d")
                .to_string();
                ensure!(
                    app.stats.day == legacy_day
                        && app.stats.hour.is_none()
                        && app.stats.focus_block.is_none(),
                    "legacy-only date header click did not select the day exclusively: day={}, hour={:?}, block={:?}",
                    app.stats.day,
                    app.stats.hour,
                    app.stats.focus_block
                );
                let point = probe_calendar_bounds("cal-legacy-4-0")?.center();
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        probe_mouse_click(window, cx, point);
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            60 => {
                let legacy_day = (clarora_gpui::data::current_study_date()
                    - chrono::Duration::days(2))
                .format("%Y-%m-%d")
                .to_string();
                ensure!(
                    app.stats.day == legacy_day
                        && app.stats.hour == Some(8)
                        && app.stats.focus_block.is_none(),
                    "clicking the legacy dot did not pass through to the underlying hour: day={}, hour={:?}, block={:?}",
                    app.stats.day,
                    app.stats.hour,
                    app.stats.focus_block
                );
                let point = probe_calendar_bounds("cal-date-6")?.center();
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        probe_mouse_click(window, cx, point);
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            61 => {
                let today = clarora_gpui::data::current_study_date()
                    .format("%Y-%m-%d")
                    .to_string();
                ensure!(
                    app.stats.day == today
                        && app.stats.hour.is_none()
                        && app.stats.focus_block.is_none(),
                    "returning to today's date header did not clear hour/block: day={}, hour={:?}, block={:?}",
                    app.stats.day,
                    app.stats.hour,
                    app.stats.focus_block
                );
                let track = probe_calendar_bounds("cal-track-6")?;
                let now_bounds = probe_calendar_bounds("cal-now-6")?;
                let now_center = now_bounds.center();
                let page_bounds = app.page_scroll.bounds();
                let page_top = f32::from(page_bounds.origin.y);
                let page_bottom = page_top + f32::from(page_bounds.size.height);
                let target_screen_y = (page_top + page_bottom) / 2.;
                if f32::from(now_center.y) < page_top + 24.
                    || f32::from(now_center.y) > page_bottom - 24.
                {
                    let max_page_y = f32::from(app.page_scroll.max_offset().y);
                    let current_y = -f32::from(app.page_scroll.offset().y);
                    let desired_y = (current_y + f32::from(now_center.y) - target_screen_y)
                        .clamp(0., max_page_y);
                    app.page_scroll.set_offset(point(px(0.), px(-desired_y)));
                    cx.notify();
                    let handle = window.window_handle();
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, move |_, window, cx| {
                            window.draw(cx).clear(cx);
                            if let (Some(track), Some(now)) = (
                                calendar_probe_bounds("cal-track-6"),
                                calendar_probe_bounds("cal-now-6"),
                            ) {
                                probe_mouse_click(
                                    window,
                                    cx,
                                    point(track.center().x, now.center().y),
                                );
                                window.draw(cx).clear(cx);
                            }
                        });
                    });
                } else {
                    let point = point(track.center().x, now_center.y);
                    let handle = window.window_handle();
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, move |_, window, cx| {
                            probe_mouse_click(window, cx, point);
                            window.draw(cx).clear(cx);
                        });
                    });
                }
                self.advance();
                return Ok(false);
            }
            62 => {
                let now = focus_timer::now_ms();
                let local = chrono::DateTime::from_timestamp_millis(now as i64)
                    .context("current timestamp out of range")?
                    .with_timezone(&chrono::Local);
                let offset =
                    chrono::Timelike::num_seconds_from_midnight(&local.time()) as i64 - 4 * 3600;
                let expected_hour = (offset.rem_euclid(24 * 3600) / 3600) as usize;
                ensure!(
                    app.stats.hour == Some(expected_hour)
                        && app.stats.focus_block.is_none()
                        && app.stats.calendar_keyboard.is_none(),
                    "clicking through the current-time line did not select the underlying hour: expected={expected_hour}, hour={:?}, block={:?}",
                    app.stats.hour,
                    app.stats.focus_block
                );
                let axis = probe_calendar_bounds("cal-axis")?;
                let grid = probe_calendar_bounds("cal-grid")?;
                let date = probe_calendar_bounds("cal-date-0")?;
                let track = probe_calendar_bounds("cal-track-0")?;
                let initial_grid = self
                    .calendar_grid_anchor
                    .context("initial calendar grid anchor missing")?;
                let initial_date = self
                    .calendar_date_anchor
                    .context("initial calendar date anchor missing")?;
                let page_offset_y = f32::from(app.page_scroll.offset().y);
                let anchor_offset_y = self
                    .calendar_page_anchor_offset
                    .context("calendar page anchor offset missing")?;
                let grid_content_y = f32::from(grid.origin.y) - page_offset_y;
                let date_content_y = f32::from(date.origin.y) - page_offset_y;
                let initial_grid_content_y = f32::from(initial_grid.origin.y) - anchor_offset_y;
                let initial_date_content_y = f32::from(initial_date.origin.y) - anchor_offset_y;
                ensure!(
                    (grid_content_y - initial_grid_content_y).abs() <= 0.5
                        && (date_content_y - initial_date_content_y).abs() <= 0.5,
                    "selection feedback resized the calendar layout: grid content y {}→{}, date content y {}→{}",
                    initial_grid_content_y,
                    grid_content_y,
                    initial_date_content_y,
                    date_content_y
                );
                self.calendar_axis_anchor = Some(axis);
                self.calendar_grid_anchor = Some(grid);
                self.calendar_date_anchor = Some(date);
                self.calendar_track_anchor = Some(track);
                self.calendar_offset_anchor =
                    Some(-f32::from(app.stats.calendar_scroll.offset().x));
                let scroll_bounds = app.stats.calendar_scroll.bounds();
                let page_bounds = app.page_scroll.bounds();
                let left = f32::from(scroll_bounds.origin.x).max(f32::from(page_bounds.origin.x));
                let right = (f32::from(scroll_bounds.origin.x)
                    + f32::from(scroll_bounds.size.width))
                .min(f32::from(page_bounds.origin.x) + f32::from(page_bounds.size.width));
                let top = f32::from(scroll_bounds.origin.y).max(f32::from(page_bounds.origin.y));
                let bottom = (f32::from(scroll_bounds.origin.y)
                    + f32::from(scroll_bounds.size.height))
                .min(f32::from(page_bounds.origin.y) + f32::from(page_bounds.size.height));
                ensure!(
                    right - left > 10. && bottom - top > 10.,
                    "calendar scroll viewport has no visible intersection with the page: scroll={scroll_bounds:?}, page={page_bounds:?}"
                );
                let scroll_center = point(px((left + right) / 2.), px((top + bottom) / 2.));
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        probe_mouse_scroll(window, cx, scroll_center, point(px(120.), px(0.)));
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            63 => {
                let axis_before = self.calendar_axis_anchor.context("axis anchor missing")?;
                let grid_before = self.calendar_grid_anchor.context("grid anchor missing")?;
                let date_before = self.calendar_date_anchor.context("date anchor missing")?;
                let track_before = self.calendar_track_anchor.context("track anchor missing")?;
                let offset_before = self
                    .calendar_offset_anchor
                    .context("scroll offset anchor missing")?;
                let axis_after = probe_calendar_bounds("cal-axis")?;
                let grid_after = probe_calendar_bounds("cal-grid")?;
                let date_after = probe_calendar_bounds("cal-date-0")?;
                let track_after = probe_calendar_bounds("cal-track-0")?;
                let offset_after = -f32::from(app.stats.calendar_scroll.offset().x);
                let offset_delta = offset_after - offset_before;
                let grid_dx = f32::from(grid_after.origin.x) - f32::from(grid_before.origin.x);
                ensure!(
                    offset_delta.abs() >= 1.0
                        && (grid_dx + offset_delta).abs() <= 2.0
                        && (f32::from(date_after.origin.x)
                            - f32::from(date_before.origin.x)
                            - grid_dx)
                            .abs()
                            <= 1.0
                        && (f32::from(track_after.origin.x)
                            - f32::from(track_before.origin.x)
                            - grid_dx)
                            .abs()
                            <= 1.0
                        && (f32::from(axis_after.origin.x) - f32::from(axis_before.origin.x)).abs()
                            <= 1.0
                        && (f32::from(axis_after.origin.y) - f32::from(axis_before.origin.y)).abs()
                            <= 1.0,
                    "manual horizontal scroll moved the fixed axis or misaligned header/body: offset {}→{}, grid dx={grid_dx}",
                    offset_before,
                    offset_after
                );
                self.note_with_details(
                    "manual calendar scroll keeps the time axis fixed and header/body aligned",
                    app,
                    json!({
                        "offset_before": offset_before,
                        "offset_after": offset_after,
                        "grid_dx": grid_dx
                    }),
                )?;
                app.navigation_open = false;
                window.resize(size(px(260.), px(749.)));
                self.stats_probe_retries = 0;
                Self::draw(window, cx);
                self.advance();
                return Ok(false);
            }
            64 => {
                let scroll = &app.stats.calendar_scroll;
                let viewport = f32::from(scroll.bounds().size.width);
                let max = f32::from(scroll.max_offset().x);
                let offset = -f32::from(scroll.offset().x);
                if !app.stats_loaded()
                    || app.stats_loading()
                    || viewport <= 1.
                    || viewport >= 220.
                    || (offset - max).abs() > 1.5
                {
                    if self.stats_probe_retries < 60 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "260px calendar did not settle after resize: loaded={}, loading={}, viewport={viewport}, max={max}, offset={offset}",
                        app.stats_loaded(),
                        app.stats_loading()
                    );
                }
                let grid = probe_calendar_bounds("cal-grid")?;
                let day_width = f32::from(grid.size.width) / 7.;
                ensure!(
                    (viewport + max - f32::from(grid.size.width)).abs() <= 2.
                        && (offset - max).abs() <= 1.5,
                    "260px calendar scroll range drifted: viewport={viewport}, max={max}, offset={offset}, grid={}",
                    f32::from(grid.size.width)
                );
                let scroll_bounds = scroll.bounds();
                let mut center = probe_calendar_bounds("cal-date-6")?.center();
                let page_bounds = app.page_scroll.bounds();
                let page_top = f32::from(page_bounds.origin.y);
                let page_bottom = page_top + f32::from(page_bounds.size.height);
                if f32::from(center.y) < page_top + 24. || f32::from(center.y) > page_bottom - 24. {
                    let target_screen_y = (page_top + page_bottom) / 2.;
                    let max_page_y = f32::from(app.page_scroll.max_offset().y);
                    let current_y = -f32::from(app.page_scroll.offset().y);
                    let desired_y =
                        (current_y + f32::from(center.y) - target_screen_y).clamp(0., max_page_y);
                    if (desired_y - current_y).abs() > 0.5 {
                        app.page_scroll.set_offset(point(px(0.), px(-desired_y)));
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    center = probe_calendar_bounds("cal-date-6")?.center();
                }
                ensure!(
                    center.x >= scroll_bounds.origin.x
                        && center.x <= scroll_bounds.origin.x + scroll_bounds.size.width
                        && center.y >= scroll_bounds.origin.y
                        && center.y <= scroll_bounds.origin.y + scroll_bounds.size.height,
                    "revealed today column is outside the 260px calendar viewport: point={center:?}, viewport={scroll_bounds:?}"
                );
                self.note_with_details(
                    "260px narrow calendar keeps measured scroll range and revealed target visible",
                    app,
                    json!({
                        "viewport_width": viewport,
                        "max_offset": max,
                        "offset": offset,
                        "visible_columns": viewport / day_width,
                        "grid_width": f32::from(grid.size.width)
                    }),
                )?;
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        probe_mouse_click(window, cx, center);
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            65 => {
                let today = clarora_gpui::data::current_study_date()
                    .format("%Y-%m-%d")
                    .to_string();
                ensure!(
                    app.stats.day == today
                        && app.stats.hour.is_none()
                        && app.stats.focus_block.is_none(),
                    "header click after 260px resize did not select today exclusively: day={}, hour={:?}, block={:?}",
                    app.stats.day,
                    app.stats.hour,
                    app.stats.focus_block
                );
                let yesterday = (clarora_gpui::data::current_study_date()
                    - chrono::Duration::days(1))
                .format("%Y-%m-%d")
                .to_string();
                app.handle(Action::StatsDay(yesterday), window, cx);
                app.stats.hour = None;
                app.stats.focus_block = None;
                app.stats.calendar_keyboard = None;
                let root_focus = app.focus.clone();
                let calendar_focus = app
                    .stats
                    .calendar_focus
                    .clone()
                    .context("calendar focus handle missing")?;
                let handle = window.window_handle();
                let tab = Keystroke::parse_with_os("tab", cx.platform_info().os)
                    .expect("calendar tab key");
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        window.focus(&root_focus, cx);
                        window.draw(cx).clear(cx);
                        for _ in 0..200 {
                            window.dispatch_keystroke(tab.clone(), cx);
                            window.draw(cx).clear(cx);
                            if calendar_focus.is_focused(window) {
                                break;
                            }
                        }
                    });
                });
                self.advance();
                return Ok(false);
            }
            66 => {
                let calendar_focus = app
                    .stats
                    .calendar_focus
                    .clone()
                    .context("calendar focus handle missing")?;
                ensure!(
                    calendar_focus.is_focused(window) && app.stats.calendar_keyboard.is_none(),
                    "real Tab traversal did not reach the calendar grid with default keyboard position: focused={}, keyboard={:?}, window_focus={:?}, context={:?}",
                    calendar_focus.is_focused(window),
                    app.stats.calendar_keyboard,
                    window.focused(cx),
                    window.context_stack()
                );
                let handle = window.window_handle();
                let os = cx.platform_info().os;
                let keys = ["down", "enter"]
                    .into_iter()
                    .map(|key| Keystroke::parse_with_os(key, os).expect("calendar nav key"))
                    .collect::<Vec<_>>();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        for key in keys {
                            window.dispatch_keystroke(key, cx);
                        }
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            67 => {
                let yesterday = (clarora_gpui::data::current_study_date()
                    - chrono::Duration::days(1))
                .format("%Y-%m-%d")
                .to_string();
                ensure!(
                    app.stats.day == yesterday
                        && app.stats.hour == Some(0)
                        && app.stats.focus_block.is_none()
                        && app.stats.calendar_keyboard == Some((5, 1)),
                    "calendar keyboard navigation after real Tab failed: day={}, hour={:?}, block={:?}, keyboard={:?}",
                    app.stats.day,
                    app.stats.hour,
                    app.stats.focus_block,
                    app.stats.calendar_keyboard
                );
                let handle = window.window_handle();
                let tab = Keystroke::parse_with_os("tab", cx.platform_info().os)
                    .expect("calendar tab key");
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        window.dispatch_keystroke(tab, cx);
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            68 => {
                let record_focus = app
                    .stats
                    .calendar_record_focus
                    .borrow()
                    .first()
                    .cloned()
                    .context("no focusable daily record after tabbing out of the calendar")?;
                ensure!(
                    record_focus.is_focused(window),
                    "Tab did not leave the calendar grid for the daily record row"
                );
                self.note(
                    "real Tab enters the calendar grid, preserves default keyboard position, and exits to the daily record",
                    app,
                )?;
                self.advance();
                return Ok(false);
            }
            69 => {
                ensure!(
                    app.reading.ebook_reading.is_some(),
                    "long EPUB fixture missing before reading toolbar probe"
                );
                let viewport = window.viewport_size();
                if viewport.width < px(900.) || viewport.height < px(800.) {
                    window.resize(size(px(1100.), px(900.)));
                    self.stats_probe_retries = 0;
                    Self::draw(window, cx);
                    return Ok(false);
                }
                app.handle(Action::Page("pdf".into()), window, cx);
                ensure!(app.page == "pdf", "failed to return to document reader");
                app.reading.library_open = false;
                app.reading.toc_open = false;
                app.reading.link_import_open = false;
                reset_calendar_probe_bounds();
                app.page_scroll.set_offset(point(px(0.), px(-240.)));
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            70 => {
                let library = calendar_probe_bounds("reading-library-toggle");
                let toc = calendar_probe_bounds("reading-toc-toggle");
                let import = calendar_probe_bounds("reading-import");
                let (Some(library), Some(toc), Some(import)) = (library, toc, import) else {
                    if self.stats_probe_retries < 60 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "reading header buttons did not render: keys={:?}",
                        calendar_probe_keys()
                    );
                };
                ensure!(
                    f32::from(app.page_scroll.offset().y) <= -200.,
                    "document reader did not remain scrolled before opening library: offset={:?}",
                    app.page_scroll.offset()
                );
                ensure!(
                    library.size.height >= px(34.)
                        && toc.size.height >= px(34.)
                        && import.size.height >= px(34.)
                        && library.size.width >= px(68.)
                        && toc.size.width >= px(68.)
                        && import.size.width >= px(84.),
                    "reading toolbar buttons are too small or cramped: library={library:?}, toc={toc:?}, import={import:?}"
                );
                let handle = window.window_handle();
                let at = library.center();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        probe_mouse_click(window, cx, at);
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            71 => {
                ensure!(
                    app.reading.library_open
                        && !app.reading.toc_open
                        && !app.reading.link_import_open,
                    "library toolbar click did not open the library exclusively"
                );
                let panel = probe_calendar_bounds("reading-panel-library")
                    .context("reading library panel marker missing")?;
                let scroll = app.page_scroll.bounds();
                ensure!(
                    panel.size.width > px(200.)
                        && panel.size.height > px(60.)
                        && panel.top() >= scroll.top() - px(1.)
                        && panel.bottom() <= scroll.bottom() + px(1.)
                        && panel.left() >= scroll.left() - px(1.)
                        && panel.right() <= scroll.right() + px(1.),
                    "library panel is not visible inside the viewport while the article is scrolled: panel={panel:?}, scroll={scroll:?}, page_offset={:?}",
                    app.page_scroll.offset()
                );
                ensure!(
                    f32::from(app.page_scroll.offset().y) <= -200.,
                    "opening the library unexpectedly scrolled the article to the top: offset={:?}",
                    app.page_scroll.offset()
                );
                self.note_with_details(
                    "reading toolbar stays usable and opens a visible library panel over a scrolled article",
                    app,
                    json!({
                        "panel": {"left": f32::from(panel.left()), "top": f32::from(panel.top()), "width": f32::from(panel.size.width), "height": f32::from(panel.size.height)},
                        "page_offset_y": f32::from(app.page_scroll.offset().y)
                    }),
                )?;
                let toc = probe_calendar_bounds("reading-toc-toggle")
                    .context("reading toc button marker missing")?;
                let handle = window.window_handle();
                let at = toc.center();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        probe_mouse_click(window, cx, at);
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            72 => {
                ensure!(
                    app.reading.toc_open
                        && !app.reading.library_open
                        && !app.reading.link_import_open,
                    "toc toolbar click did not switch from library to toc"
                );
                let panel = probe_calendar_bounds("reading-panel-toc")
                    .context("reading toc panel marker missing")?;
                let scroll = app.page_scroll.bounds();
                ensure!(
                    panel.size.width > px(200.)
                        && panel.top() >= scroll.top() - px(1.)
                        && panel.bottom() <= scroll.bottom() + px(1.)
                        && f32::from(app.page_scroll.offset().y) <= -200.,
                    "toc panel is not visible inside the scrolled viewport: panel={panel:?}, scroll={scroll:?}, page_offset={:?}",
                    app.page_scroll.offset()
                );
                app.handle(Action::OpenDocumentLinkImport, window, cx);
                ensure!(
                    app.reading.link_import_open,
                    "link import action did not open the link panel"
                );
                Self::draw(window, cx);
                self.advance();
                return Ok(false);
            }
            73 => {
                let panel = probe_calendar_bounds("reading-panel-link")
                    .context("reading link import panel marker missing")?;
                let scroll = app.page_scroll.bounds();
                ensure!(
                    app.reading.link_import_open
                        && !app.reading.library_open
                        && !app.reading.toc_open,
                    "link import panel state is not exclusive"
                );
                ensure!(
                    panel.size.width > px(260.)
                        && panel.top() >= scroll.top() - px(1.)
                        && panel.bottom() <= scroll.bottom() + px(1.)
                        && panel.left() >= scroll.left() - px(1.)
                        && panel.right() <= scroll.right() + px(1.),
                    "link import panel is not visible inside the scrolled viewport: panel={panel:?}, scroll={scroll:?}"
                );
                self.note(
                    "reading link import panel stays visible without scrolling the article to the top",
                    app,
                )?;
                let stored = app
                    .focus_notes
                    .iter()
                    .find_map(|note| note.images.first().cloned())
                    .context("UI smoke fixture is missing a focus-note image for preview copy")?;
                app.handle(Action::FocusNotePreview(stored), window, cx);
                ensure!(
                    app.focus_note_preview.is_some(),
                    "focus note preview did not open for right-click copy check"
                );
                self.preview_opened_at = Some(Instant::now());
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            74 => {
                let opened = self
                    .preview_opened_at
                    .context("focus note preview start time missing")?;
                if opened.elapsed() < Duration::from_millis(200) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                #[cfg(target_os = "macos")]
                {
                    let viewport = window.viewport_size();
                    let at = point(viewport.width * 0.5, viewport.height * 0.5);
                    self.preview_clipboard =
                        Some(preview_pasteboard::Restore(preview_pasteboard::snapshot()));
                    let handle = window.window_handle();
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, move |_, window, cx| {
                            probe_mouse_right_click(window, cx, at);
                        });
                    });
                    self.preview_opened_at = Some(Instant::now());
                }
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            75 => {
                #[cfg(target_os = "macos")]
                {
                    let clicked = self
                        .preview_opened_at
                        .context("focus note preview click time missing")?;
                    if clicked.elapsed() < Duration::from_millis(100) {
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    let stored = app
                        .focus_note_preview
                        .as_ref()
                        .context("focus note preview missing before right-click copy")?
                        .stored
                        .clone();
                    ensure!(
                        app.focus_note_preview.is_some(),
                        "right-click on focus note preview closed the overlay"
                    );
                    ensure!(
                        app.status.contains("已复制图片到剪贴板"),
                        "right-click on focus note preview did not copy image: status={:?}",
                        app.status
                    );
                    let expected = fs::read(focus_notes::image_path(&app.lib, &stored)?)?;
                    let actual = preview_pasteboard::png()
                        .context("right-click on focus note preview did not write PNG clipboard")?;
                    ensure!(
                        actual == expected,
                        "right-click on focus note preview wrote wrong PNG bytes"
                    );
                    self.preview_clipboard.take();
                    self.note("focus note preview right-click copies image", app)?;
                }
                app.handle(Action::FocusNotePreviewClose, window, cx);
                ensure!(
                    app.focus_note_preview.is_none(),
                    "focus note preview did not close after right-click copy check"
                );
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            76 => {
                app.handle(Action::Page("skills".into()), window, cx);
                ensure!(
                    app.page == "skills",
                    "knowledge base navigation failed: page={}",
                    app.page
                );
                ensure!(
                    !app.learning_skills.book.skills().is_empty()
                        && !app.knowledge.annotations.is_empty()
                        && !app.knowledge.notes.is_empty(),
                    "knowledge base did not load all three types: skills={}, annotations={}, notes={}",
                    app.learning_skills.book.skills().len(),
                    app.knowledge.annotations.len(),
                    app.knowledge.notes.len()
                );
                ensure!(
                    app.knowledge
                        .notes
                        .iter()
                        .all(|note| !note.id.starts_with("focus:")
                            && !note.body.contains("图片想法")),
                    "focus notes leaked into knowledge base notes: {:?}",
                    app.knowledge.notes
                );
                let extracted_sources = clarora_gpui::learning_skill_extract::collect(&app.lib)?;
                ensure!(
                    extracted_sources
                        .iter()
                        .all(|source| !source.key.starts_with("note:focus:")),
                    "focus notes leaked into Skill extraction sources: {:?}",
                    extracted_sources
                        .iter()
                        .map(|source| &source.key)
                        .collect::<Vec<_>>()
                );
                let counts = app.knowledge_probe_counts(cx);
                ensure!(
                    counts.0 >= 1 && counts.1 >= 1 && counts.2 >= 1,
                    "knowledge base initial fixture counts wrong: {counts:?}"
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::Filter("annotation".into())),
                    window,
                    cx,
                );
                ensure!(
                    app.knowledge.filter == knowledge_ui::Filter::Annotation
                        && matches!(
                            app.knowledge.selected,
                            Some(knowledge_ui::Selection::Annotation(_))
                        ),
                    "knowledge base annotation filter/selection failed: filter={:?}, selected={:?}",
                    app.knowledge.filter,
                    app.knowledge.selected
                );
                self.note("knowledge base loads Skills, annotations and notes and shows annotation detail", app)?;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            77 => {
                app.handle(
                    Action::Skill(crate::domains::skills::Command::Filter("note".into())),
                    window,
                    cx,
                );
                ensure!(
                    app.knowledge.filter == knowledge_ui::Filter::Note
                        && matches!(
                            app.knowledge.selected,
                            Some(knowledge_ui::Selection::Note(_))
                        ),
                    "knowledge base note filter/selection failed: filter={:?}, selected={:?}",
                    app.knowledge.filter,
                    app.knowledge.selected
                );
                self.note("knowledge base note tab selects and renders a note", app)?;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            78 => {
                app.handle(
                    Action::Skill(crate::domains::skills::Command::Filter("skill".into())),
                    window,
                    cx,
                );
                ensure!(
                    app.knowledge.filter == knowledge_ui::Filter::Skill
                        && matches!(
                            app.knowledge.selected,
                            Some(knowledge_ui::Selection::Skill(_))
                        ),
                    "knowledge base skill filter/selection failed: filter={:?}, selected={:?}",
                    app.knowledge.filter,
                    app.knowledge.selected
                );
                self.note(
                    "knowledge base Skill tab selects and renders the Skill detail",
                    app,
                )?;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            79 => {
                app.set(
                    crate::InputKey::SkillSearch,
                    "skillhubannotation",
                    window,
                    cx,
                );
                ensure!(
                    app.knowledge_probe_counts(cx) == (0, 1, 0),
                    "knowledge search did not isolate annotation: {:?}",
                    app.knowledge_probe_counts(cx)
                );
                app.set(crate::InputKey::SkillSearch, "smokeskillonly", window, cx);
                ensure!(
                    app.knowledge_probe_counts(cx) == (1, 0, 0),
                    "knowledge search did not isolate Skill: {:?}",
                    app.knowledge_probe_counts(cx)
                );
                app.set(crate::InputKey::SkillSearch, "skillhubcardnote", window, cx);
                ensure!(
                    app.knowledge_probe_counts(cx) == (0, 0, 1),
                    "knowledge search did not isolate card note: {:?}",
                    app.knowledge_probe_counts(cx)
                );
                app.set(crate::InputKey::SkillSearch, "图片想法", window, cx);
                ensure!(
                    app.knowledge_probe_counts(cx) == (0, 0, 0),
                    "knowledge search matched excluded focus note: {:?}",
                    app.knowledge_probe_counts(cx)
                );
                app.set(crate::InputKey::SkillSearch, "", window, cx);
                self.note(
                    "knowledge base unified search covers Skills, annotations and notes",
                    app,
                )?;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            80 => {
                ensure!(
                    !crate::NAV_ORDER.contains(&"stats")
                        && crate::NAV_ORDER.len() == 15
                        && crate::NAV_ORDER
                            .iter()
                            .filter(|key| **key == "plan")
                            .count()
                            == 1,
                    "merged sidebar still exposes stats or has wrong item count: {:?}",
                    crate::NAV_ORDER
                );
                let plan_index = crate::NAV_ORDER
                    .iter()
                    .position(|key| *key == "plan")
                    .context("merged sidebar is missing plan")?;
                ensure!(
                    crate::NAV_ORDER.get(plan_index + 1) == Some(&"skills"),
                    "plan is not the first item in the My section: {:?}",
                    crate::NAV_ORDER
                );
                ensure!(
                    crate::PAGES.iter().any(|(key, _, _)| *key == "plan")
                        && crate::PAGES.iter().any(|(key, _, _)| *key == "stats")
                        && app.ui_lang.page("plan").0 == "学习路线"
                        && app.ui_lang.page("stats").0 == "学习统计",
                    "internal plan/stats routes or page names changed"
                );
                self.note(
                    "merged sidebar keeps plan/stats routes and hides the stats entry",
                    app,
                )?;

                app.handle(Action::Page("plan".into()), window, cx);
                ensure!(
                    app.page == "plan" && app.plan_stats_tab == "plan",
                    "entering plan did not remember the plan tab: page={}, tab={}",
                    app.page,
                    app.plan_stats_tab
                );
                app.handle(Action::Page("stats".into()), window, cx);
                ensure!(
                    app.page == "stats"
                        && app.plan_stats_tab == "stats"
                        && app.sidebar_click_target("plan").is_none(),
                    "entering stats did not remember the stats tab or repeated the jump: page={}, tab={}",
                    app.page,
                    app.plan_stats_tab
                );
                app.handle(Action::Page("settings".into()), window, cx);
                ensure!(
                    app.sidebar_click_target("plan").as_deref() == Some("stats"),
                    "merged sidebar did not remember stats after leaving the page"
                );
                let stats_target = app
                    .sidebar_click_target("plan")
                    .context("merged sidebar lost its stats target")?;
                app.handle(Action::Page(stats_target), window, cx);
                ensure!(
                    app.page == "stats" && app.plan_stats_tab == "stats",
                    "merged sidebar did not restore the stats tab: page={}, tab={}",
                    app.page,
                    app.plan_stats_tab
                );
                app.handle(Action::Page("plan".into()), window, cx);
                ensure!(
                    app.page == "plan"
                        && app.plan_stats_tab == "plan"
                        && app.sidebar_click_target("plan").is_none(),
                    "switching to the plan tab did not update memory: page={}, tab={}",
                    app.page,
                    app.plan_stats_tab
                );
                app.handle(Action::Page("listening".into()), window, cx);
                ensure!(
                    app.sidebar_click_target("plan").as_deref() == Some("plan"),
                    "merged sidebar did not remember plan after leaving the page"
                );
                let plan_target = app
                    .sidebar_click_target("plan")
                    .context("merged sidebar lost its plan target")?;
                app.handle(Action::Page(plan_target), window, cx);
                ensure!(
                    app.page == "plan" && app.plan_stats_tab == "plan",
                    "merged sidebar did not restore the plan tab: page={}, tab={}",
                    app.page,
                    app.plan_stats_tab
                );
                self.note(
                    "merged sidebar restores remembered plan/stats tab in both directions",
                    app,
                )?;

                self.plan_stats_revision = Some(app.data.revision);
                reset_calendar_probe_bounds();
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            81 => {
                if self.plan_stats_revision == Some(app.data.revision) {
                    if self.stats_probe_retries < 60 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("plan page data did not refresh for today's summary probe");
                }
                let today = clarora_gpui::data::current_study_date()
                    .format("%Y-%m-%d")
                    .to_string();
                app.data.focus_by_day.insert(today.clone(), 34.6);
                app.data.stats.retain(|row| text(row, "day") != today);
                let stats_row = json!({
                    "day": today,
                    "listen_seconds": 1200.0,
                    "review_count": 12,
                    "pomodoro_count": 0
                });
                app.data.stats.push(
                    stats_row
                        .as_object()
                        .cloned()
                        .context("today stats fixture is not an object")?,
                );
                let summary = app
                    .plan_today_stats_summary()
                    .context("today learning data produced no summary")?;
                ensure!(
                    summary == "今日：专注 35 分钟 · 听力 20 分钟 · 复习 12 卡 ›",
                    "today summary did not round and join metrics: {summary:?}"
                );
                let language = app.ui_lang;
                app.ui_lang = UiLang::Es;
                let spanish = app
                    .plan_today_stats_summary()
                    .context("Spanish today summary is empty")?;
                app.ui_lang = language;
                ensure!(
                    spanish == "Hoy: Enfoque 35 min · Escucha 20 min · Repaso 12 tarjetas ›",
                    "Spanish today summary is not localized: {spanish:?}"
                );
                self.note(
                    "plan today summary reports rounded localized non-zero metrics",
                    app,
                )?;
                reset_calendar_probe_bounds();
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            82 => {
                let (Some(plan_tab), Some(stats_tab), Some(chip)) = (
                    calendar_probe_bounds("plan-stats-tab-plan"),
                    calendar_probe_bounds("plan-stats-tab-stats"),
                    calendar_probe_bounds("plan-today-stats-chip"),
                ) else {
                    if self.stats_probe_retries < 60 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "plan/stats header bounds missing: keys={:?}",
                        calendar_probe_keys()
                    );
                };
                ensure!(
                    plan_tab.size.width > px(0.)
                        && plan_tab.size.height > px(0.)
                        && stats_tab.size.width > px(0.)
                        && stats_tab.size.height > px(0.)
                        && chip.size.width > px(0.)
                        && chip.size.height > px(0.)
                        && plan_tab.origin.x < stats_tab.origin.x,
                    "plan/stats tab or today chip layout is invalid: plan={plan_tab:?}, stats={stats_tab:?}, chip={chip:?}"
                );
                let handle = window.window_handle();
                let at = chip.center();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        probe_mouse_click(window, cx, at);
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            83 => {
                ensure!(
                    app.page == "stats" && app.plan_stats_tab == "stats",
                    "clicking today stats chip did not open stats: page={}, tab={}",
                    app.page,
                    app.plan_stats_tab
                );
                self.note("plan today stats chip opens the stats tab", app)?;
                reset_calendar_probe_bounds();
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            84 => {
                let (Some(plan_tab), Some(stats_tab)) = (
                    calendar_probe_bounds("plan-stats-tab-plan"),
                    calendar_probe_bounds("plan-stats-tab-stats"),
                ) else {
                    if self.stats_probe_retries < 60 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "plan/stats tab bounds missing after switching pages: keys={:?}",
                        calendar_probe_keys()
                    );
                };
                ensure!(
                    plan_tab.size.width > px(0.)
                        && plan_tab.size.height > px(0.)
                        && stats_tab.size.width > px(0.)
                        && stats_tab.size.height > px(0.),
                    "plan/stats tabs disappeared after switching pages: plan={plan_tab:?}, stats={stats_tab:?}"
                );
                self.plan_stats_revision = Some(app.data.revision);
                let handle = window.window_handle();
                let at = plan_tab.center();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, window, cx| {
                        probe_mouse_click(window, cx, at);
                        window.draw(cx).clear(cx);
                    });
                });
                self.advance();
                return Ok(false);
            }
            85 => {
                ensure!(
                    app.page == "plan" && app.plan_stats_tab == "plan",
                    "clicking plan tab did not return to plan: page={}, tab={}",
                    app.page,
                    app.plan_stats_tab
                );
                if self.plan_stats_revision == Some(app.data.revision) {
                    if self.stats_probe_retries < 60 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("plan page data did not refresh after tab switch");
                }
                self.note(
                    "plan/stats header tabs switch pages through real pointer clicks",
                    app,
                )?;
                let today = clarora_gpui::data::current_study_date()
                    .format("%Y-%m-%d")
                    .to_string();
                app.data.focus_by_day.remove(&today);
                app.data.stats.retain(|row| text(row, "day") != today);
                ensure!(
                    app.plan_today_stats_summary().is_none(),
                    "zero today metrics still produced a summary: {:?}",
                    app.plan_today_stats_summary()
                );
                reset_calendar_probe_bounds();
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            86 => {
                if calendar_probe_bounds("plan-stats-tab-plan").is_none()
                    || calendar_probe_bounds("plan-stats-tab-stats").is_none()
                {
                    if self.stats_probe_retries < 60 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("plan/stats header did not render after clearing today's data");
                }
                ensure!(
                    app.plan_today_stats_summary().is_none()
                        && calendar_probe_bounds("plan-today-stats-chip").is_none(),
                    "all-zero today metrics still rendered the summary chip: {:?}",
                    calendar_probe_bounds("plan-today-stats-chip")
                );
                self.note(
                    "all-zero today metrics hide the plan summary chip without noise",
                    app,
                )?;
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            87 => {
                let media_dir = app.lib.root.join("media");
                fs::create_dir_all(&media_dir)?;
                let audio_path = media_dir.join("skill-occurrence-smoke.wav");
                let mut wav = hound::WavWriter::create(
                    &audio_path,
                    hound::WavSpec {
                        channels: 1,
                        sample_rate: 16_000,
                        bits_per_sample: 16,
                        sample_format: hound::SampleFormat::Int,
                    },
                )?;
                for n in 0..64_000u32 {
                    wav.write_sample(((n as f32 / 12.).sin() * 1500.) as i16)?;
                }
                wav.finalize()?;
                let subtitle_path = media_dir.join("skill-occurrence-smoke.srt");
                let timestamp = |ms: u32| format!("00:00:{:02},{:03}", (ms / 1000) % 60, ms % 1000);
                let mut srt = String::new();
                for (index, start) in [200u32, 700, 1200, 1700, 2200, 2700, 3200]
                    .into_iter()
                    .enumerate()
                {
                    let end = start + 400;
                    srt.push_str(&format!(
                        "{}\n{} --> {}\nSmoke phrase audio line {}.\n\n",
                        index + 1,
                        timestamp(start),
                        timestamp(end),
                        index + 1
                    ));
                }
                fs::write(&subtitle_path, srt)?;
                app.lib.put(
                    "listening_practices",
                    json!({"id":OCC_PRACTICE_ID,"name":"Podcast Ep.12"}),
                )?;
                app.lib.put(
                    "listening_audios",
                    json!({
                        "id":OCC_AUDIO_ID,
                        "practice_id":OCC_PRACTICE_ID,
                        "name":"Podcast Ep.12",
                        "audio_uri":audio_path.to_string_lossy(),
                        "subtitle_uri":subtitle_path.to_string_lossy()
                    }),
                )?;
                app.lib.put(
                    "sentence_cards",
                    json!({
                        "id":"skill-occ-sentence",
                        "text":"A smoke phrase in a sentence card.",
                        "translation":"句子卡",
                        "notes":""
                    }),
                )?;
                app.lib.put(
                    "ai_cards",
                    json!({
                        "id":"skill-occ-ai",
                        "question":"What does smoke phrase mean?",
                        "answer":"A test phrase.",
                        "context_text":""
                    }),
                )?;
                clarora_gpui::annotations::save(
                    &app.lib,
                    &clarora_gpui::annotations::Annotation {
                        id: "skill-occ-annotation".into(),
                        target_kind: clarora_gpui::annotations::AUDIO.into(),
                        target_id: OCC_AUDIO_ID.into(),
                        start: 0.7,
                        end: 1.1,
                        quote: "smoke phrase".into(),
                        cue_text: "A smoke phrase spoken in class.".into(),
                        note: "Occurrence fixture annotation.".into(),
                        created_at: "2026-12-25 00:00:00".into(),
                        updated_at: "2026-12-25 00:00:00".into(),
                    },
                )?;
                let book = clarora_gpui::learning_skills::SkillBook::load(&app.lib.root)?;
                let saved = book.upsert(
                    &app.lib.root,
                    &clarora_gpui::learning_skills::Skill {
                        id: String::new(),
                        title: OCC_SKILL_TITLE.into(),
                        summary: "Occurrence preview smoke fixture".into(),
                        examples: vec![],
                        patterns: vec!["smoke phrase".into(), "phrase".into()],
                        sources: vec![],
                        enabled: false,
                    },
                )?;
                let skill_id = saved
                    .skills()
                    .iter()
                    .rev()
                    .find(|skill| skill.title == OCC_SKILL_TITLE)
                    .map(|skill| skill.id.clone())
                    .context("occurrence smoke skill missing after upsert")?;
                app.handle(Action::Page("skills".into()), window, cx);
                ensure!(app.page == "skills", "failed to enter knowledge page");
                app.reload_learning_skills();
                app.handle(
                    Action::Skill(crate::domains::skills::Command::Select(skill_id.clone())),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.selected.as_deref() == Some(skill_id.as_str())
                        && app
                            .learning_skills
                            .book
                            .skills()
                            .iter()
                            .any(|skill| skill.id == skill_id && !skill.enabled),
                    "paused occurrence Skill was not selected"
                );
                app.learning_skills.detail.audition =
                    Some(clarora_gpui::sentence_search::Audition::new(
                        clarora_gpui::media::Player::without_audio_device(),
                    ));
                self.skill_occ_id = Some(skill_id);
                self.stats_probe_retries = 0;
                self.note(
                    "paused Skill occurrence fixture with 7 audio + 2 card + 1 annotation hits selected",
                    app,
                )?;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            88 => {
                if app.learning_skills.detail.scanning
                    || app.learning_skills.detail.result.is_none()
                {
                    if !app.learning_skills.detail.error.is_empty() {
                        anyhow::bail!(
                            "skill occurrence scan failed: {}",
                            app.learning_skills.detail.error
                        );
                    }
                    if self.stats_probe_retries < 100 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "skill occurrence scan timed out: scanning={}, result={}, loading={}",
                        app.learning_skills.detail.scanning,
                        app.learning_skills.detail.result.is_some(),
                        app.learning_skills.detail.controller.is_loading()
                    );
                }
                let result = app
                    .learning_skills
                    .detail
                    .result
                    .clone()
                    .context("skill occurrence result missing")?;
                ensure!(
                    result.total_hits == 10 && result.occurrences.len() == 10 && !result.truncated,
                    "occurrence count mismatch: total={}, len={}, truncated={}",
                    result.total_hits,
                    result.occurrences.len(),
                    result.truncated
                );
                ensure!(
                    app.learning_skills.detail_count_text(UiLang::Zh) == "共 10 处",
                    "header count text mismatch: {:?}",
                    app.learning_skills.detail_count_text(UiLang::Zh)
                );
                let kinds = app.learning_skills.detail_occurrence_kinds();
                ensure!(
                    kinds.contains(&OccurrenceKind::Audio)
                        && kinds.contains(&OccurrenceKind::Card)
                        && kinds.contains(&OccurrenceKind::Annotation)
                        && !kinds.contains(&OccurrenceKind::Video),
                    "occurrence kinds mismatch: {kinds:?}"
                );
                for occurrence in &result.occurrences {
                    ensure!(
                        !occurrence.matched_ranges.is_empty(),
                        "occurrence without matched ranges: {occurrence:?}"
                    );
                    ensure!(
                        occurrence.matched_ranges.len() == 1
                            && occurrence
                                .matched_ranges
                                .windows(2)
                                .all(|pair| pair[0].end < pair[1].start),
                        "overlapping patterns were not merged into one non-overlapping range: {:?} text={:?}",
                        occurrence.matched_ranges,
                        occurrence.text
                    );
                    for range in &occurrence.matched_ranges {
                        ensure!(
                            range.end <= occurrence.text.len()
                                && occurrence.text.is_char_boundary(range.start)
                                && occurrence.text.is_char_boundary(range.end)
                                && occurrence.text[range.clone()]
                                    .eq_ignore_ascii_case("smoke phrase"),
                            "occurrence range mismatch: {range:?} text={:?}",
                            occurrence.text
                        );
                    }
                }
                ensure!(
                    !app.learning_skills.detail.expanded
                        && app.learning_skills.detail_visible_indices().len() == 5,
                    "detail occurrences must default to the first 5 rows"
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OccurrencesToggleExpand),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.detail.expanded
                        && app.learning_skills.detail_visible_indices().len() == 10,
                    "expanding detail occurrences did not reveal all 10 rows"
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OccurrenceFilter(
                        "audio".into(),
                    )),
                    window,
                    cx,
                );
                let audio_indices = app.learning_skills.detail_visible_indices();
                ensure!(
                    app.learning_skills.detail.kind_filter == Some(OccurrenceKind::Audio)
                        && audio_indices.len() == 7
                        && audio_indices.iter().all(|index| {
                            result
                                .occurrences
                                .get(*index)
                                .is_some_and(|occ| occ.kind == OccurrenceKind::Audio)
                        }),
                    "audio kind filter did not isolate 7 audio hits: {audio_indices:?}"
                );
                let locate_index = result
                    .occurrences
                    .iter()
                    .position(|occ| {
                        matches!(
                            &occ.target,
                            OccurrenceTarget::Audio { start, .. }
                                if (*start - OCC_LOCATE_START).abs() < 0.001
                        )
                    })
                    .context("audio occurrence at 1.2s missing")?;
                ensure!(
                    result.occurrences[locate_index].audition.is_some()
                        && result.occurrences[locate_index].media_available,
                    "audio locate occurrence is missing audition metadata"
                );
                self.skill_occ_locate_index = Some(locate_index);
                self.note(
                    "detail occurrence preview shows accurate count, defaults to 5, expands all, and filters by kind",
                    app,
                )?;
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            89 => {
                let index = self
                    .skill_occ_locate_index
                    .context("audio occurrence locate index missing")?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OccurrenceAudition(index)),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.detail.audition_occurrence == Some(index)
                        && app.learning_skills.audition_active(index),
                    "audio occurrence audition did not start"
                );
                let queue = app
                    .learning_skills
                    .detail
                    .audition
                    .as_ref()
                    .context("detail audition player missing")?;
                ensure!(
                    queue.index == Some(0)
                        && !queue.finished
                        && app.learning_skills.detail.audition_hits.len() == 1,
                    "audio occurrence audition queue is not a single sentence"
                );
                self.note(
                    "audio occurrence audition starts a single-sentence independent player",
                    app,
                )?;
                // Switching to a kind filter that hides the auditioned row must
                // stop the hidden player instead of leaving it playing.
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OccurrenceFilter(
                        "card".into(),
                    )),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.detail.kind_filter == Some(OccurrenceKind::Card)
                        && app.learning_skills.detail.audition_occurrence.is_none()
                        && app.learning_skills.detail.audition_hits.is_empty()
                        && app
                            .learning_skills
                            .detail
                            .audition
                            .as_ref()
                            .is_none_or(|queue| queue.index.is_none()),
                    "switching occurrence filter away from the auditioned kind did not stop hidden audition"
                );
                self.note("switching occurrence filter stops the hidden audition", app)?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OccurrenceFilter(
                        "audio".into(),
                    )),
                    window,
                    cx,
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OccurrenceAudition(index)),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.detail.kind_filter == Some(OccurrenceKind::Audio)
                        && app.learning_skills.audition_active(index),
                    "audio audition did not restart after restoring the audio filter"
                );
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            90 => {
                let index = self
                    .skill_occ_locate_index
                    .context("audio occurrence locate index missing")?;
                let skill_id = self
                    .skill_occ_id
                    .clone()
                    .context("occurrence Skill ID missing")?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OccurrenceLocate(index)),
                    window,
                    cx,
                );
                ensure!(
                    app.page == "listening"
                        && app.audio.current_id == OCC_AUDIO_ID
                        && app.audio.practice_id == OCC_PRACTICE_ID,
                    "audio locate did not open the audio: page={}, current={}, practice={}",
                    app.page,
                    app.audio.current_id,
                    app.audio.practice_id
                );
                ensure!(
                    app.lib.setting("library_group")? == OCC_PRACTICE_ID
                        && app.audio.pending_repeat_position == Some(OCC_LOCATE_START)
                        && app
                            .nav_history
                            .last()
                            .is_some_and(|entry| entry.page == "skills"),
                    "audio locate did not record history or target time"
                );
                ensure!(
                    app.learning_skills.selected.as_deref() == Some(skill_id.as_str()),
                    "audio locate lost the selected Skill"
                );
                ensure!(
                    app.learning_skills.detail.audition_occurrence.is_none()
                        && app
                            .learning_skills
                            .detail
                            .audition
                            .as_ref()
                            .is_none_or(|queue| queue.index.is_none())
                        && app.learning_skills.detail.audition_hits.is_empty()
                        && app.learning_skills.detail.result.is_none()
                        && !app.learning_skills.detail.scanning
                        && !app.learning_skills.detail.controller.is_loading()
                        && !app.learning_skills.detail.expanded
                        && app.learning_skills.detail.kind_filter.is_none(),
                    "leaving skills for audio locate did not stop audition and clear scan state"
                );
                self.stats_probe_retries = 0;
                self.advance();
                return Ok(false);
            }
            91 => {
                let audio_path = app
                    .lib
                    .root
                    .join("media")
                    .join("skill-occurrence-smoke.wav");
                let ready = clarora_gpui::video_progress::same_media_path(
                    Path::new(&app.media.snapshot.path),
                    &audio_path,
                ) && app.media.snapshot.duration > 0.
                    && (app.media.snapshot.position - OCC_LOCATE_START).abs() < 0.35;
                if !ready {
                    if self.stats_probe_retries < 120 {
                        self.stats_probe_retries += 1;
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "located audio did not seek to {OCC_LOCATE_START}s: path={:?}, position={}, duration={}, error={:?}",
                        app.media.snapshot.path,
                        app.media.snapshot.position,
                        app.media.snapshot.duration,
                        app.media.snapshot.error
                    );
                }
                let skill_id = self
                    .skill_occ_id
                    .clone()
                    .context("occurrence Skill ID missing")?;
                app.handle(Action::NavigateBack, window, cx);
                ensure!(
                    app.page == "skills"
                        && app.learning_skills.selected.as_deref() == Some(skill_id.as_str()),
                    "global back did not restore skills with the same Skill selected: page={}, selected={:?}",
                    app.page,
                    app.learning_skills.selected
                );
                self.note(
                    "audio occurrence locate seeks the source audio and NavigationBack restores the selected Skill",
                    app,
                )?;
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            92 => {
                if app.learning_skills.detail.scanning
                    || app.learning_skills.detail.result.is_none()
                {
                    if self.stats_probe_retries < 100 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("skill occurrence rescan after back timed out");
                }
                let skill_id = self
                    .skill_occ_id
                    .clone()
                    .context("occurrence Skill ID missing")?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::Edit),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.editing
                        && app.learning_skills.draft_id == skill_id
                        && app.learning_skills.draft.pending.is_some(),
                    "entering edit mode did not schedule a debounced draft scan"
                );
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            93 => {
                if app.learning_skills.draft_busy() || app.learning_skills.draft.result.is_none() {
                    if self.stats_probe_retries < 100 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "editor draft scan timed out: pending={}, scanning={}, error={}",
                        app.learning_skills.draft.pending.is_some(),
                        app.learning_skills.draft.scanning,
                        app.learning_skills.draft.error
                    );
                }
                ensure!(
                    app.learning_skills
                        .draft
                        .result
                        .as_ref()
                        .is_some_and(|result| result.total_hits == 10),
                    "editor initial draft count was not 10"
                );
                ensure!(
                    app.learning_skills.draft_status_text(UiLang::Zh)
                        == "当前写法可在已有资料中命中 10 处",
                    "editor draft status text mismatch: {:?}",
                    app.learning_skills.draft_status_text(UiLang::Zh)
                );
                let nonmatch = "zzz-not-present-anywhere 98765";
                app.inputs
                    .textarea(crate::InputKey::SkillPatterns)
                    .update(cx, |input, cx| {
                        input.replace_all(nonmatch, window, cx);
                        cx.emit(InputEvent::Change);
                    });
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            94 => {
                if app.learning_skills.draft_busy() || app.learning_skills.draft.result.is_none() {
                    if self.stats_probe_retries < 100 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("editor non-matching draft scan timed out");
                }
                ensure!(
                    app.learning_skills
                        .draft
                        .result
                        .as_ref()
                        .is_some_and(|result| result.total_hits == 0),
                    "non-matching draft patterns still reported hits"
                );
                ensure!(
                    app.learning_skills.draft_status_text(UiLang::Zh)
                        == "当前写法暂未在已有资料中命中"
                        && app.learning_skills.draft_sample_indices().is_empty(),
                    "editor non-matching status or preview mismatch: {:?}",
                    app.learning_skills.draft_status_text(UiLang::Zh)
                );
                app.inputs
                    .textarea(crate::InputKey::SkillPatterns)
                    .update(cx, |input, cx| {
                        input.replace_all("SMOKE PHRASE", window, cx);
                        cx.emit(InputEvent::Change);
                    });
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            95 => {
                if app.learning_skills.draft_busy() || app.learning_skills.draft.result.is_none() {
                    if self.stats_probe_retries < 100 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("editor matching draft scan timed out");
                }
                ensure!(
                    app.learning_skills
                        .draft
                        .result
                        .as_ref()
                        .is_some_and(|result| result.total_hits == 10)
                        && app.learning_skills.draft_status_text(UiLang::Zh)
                            == "当前写法可在已有资料中命中 10 处",
                    "editor draft did not match patterns case-insensitively: {:?}",
                    app.learning_skills.draft_status_text(UiLang::Zh)
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::DraftPreviewToggle),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.draft.expanded
                        && app.learning_skills.draft_sample_indices().len() == 3,
                    "editor draft preview did not expand to 3 sample rows"
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::CancelEdit),
                    window,
                    cx,
                );
                ensure!(
                    !app.learning_skills.editing
                        && app.learning_skills.draft.pending.is_none()
                        && !app.learning_skills.draft.scanning
                        && app.learning_skills.draft.result.is_none()
                        && !app.learning_skills.draft.expanded
                        && !app.learning_skills.detail.expanded
                        && app.learning_skills.detail.kind_filter.is_none()
                        && app.learning_skills.selected == self.skill_occ_id
                        && app.learning_skills.detail.scanning,
                    "cancelling edit did not reset preview state and start a new detail scan"
                );
                self.note(
                    "editor draft preview tracks matching and non-matching patterns, expands 3 samples, and cancel resets state",
                    app,
                )?;
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            96 => {
                if app.learning_skills.detail.scanning
                    || app.learning_skills.detail.result.is_none()
                {
                    if self.stats_probe_retries < 100 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("detail scan after cancel edit timed out");
                }
                let result = app
                    .learning_skills
                    .detail
                    .result
                    .clone()
                    .context("detail result missing before leave test")?;
                ensure!(
                    result.total_hits == 10
                        && !app.learning_skills.detail.expanded
                        && app.learning_skills.detail.kind_filter.is_none(),
                    "detail scan after cancel edit did not reset view state"
                );
                let audio_index = result
                    .occurrences
                    .iter()
                    .position(|occ| {
                        matches!(
                            &occ.target,
                            OccurrenceTarget::Audio { start, .. }
                                if (*start - OCC_LOCATE_START).abs() < 0.001
                        )
                    })
                    .context("audio occurrence missing before leave test")?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OccurrenceAudition(
                        audio_index,
                    )),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.audition_active(audio_index),
                    "audio audition did not start before leaving skills"
                );
                app.handle(Action::Page("settings".into()), window, cx);
                let skill_id = self
                    .skill_occ_id
                    .clone()
                    .context("occurrence Skill ID missing")?;
                ensure!(app.page == "settings", "failed to leave skills page");
                ensure!(
                    app.learning_skills.selected.as_deref() == Some(skill_id.as_str()),
                    "leaving skills dropped the selected Skill ID"
                );
                ensure!(
                    app.learning_skills.detail.audition_occurrence.is_none()
                        && app
                            .learning_skills
                            .detail
                            .audition
                            .as_ref()
                            .is_none_or(|queue| queue.index.is_none())
                        && app.learning_skills.detail.audition_hits.is_empty()
                        && app.learning_skills.detail.result.is_none()
                        && !app.learning_skills.detail.scanning
                        && !app.learning_skills.detail.controller.is_loading()
                        && app.learning_skills.detail.key.is_empty()
                        && !app.learning_skills.detail.expanded
                        && app.learning_skills.detail.kind_filter.is_none()
                        && app.learning_skills.draft.pending.is_none()
                        && !app.learning_skills.draft.scanning
                        && app.learning_skills.draft.result.is_none()
                        && !app.learning_skills.draft.controller.is_loading(),
                    "leaving skills did not stop audition and clear scan states"
                );
                self.note(
                    "leaving skills stops occurrence audition and clears scan state while keeping the Skill selection",
                    app,
                )?;
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            97 => {
                if app.page != "skills" {
                    app.handle(Action::NavigateBack, window, cx);
                    ensure!(
                        app.page == "skills",
                        "back from settings did not return to skills"
                    );
                }
                if app.learning_skills.detail.scanning
                    || app.learning_skills.detail.result.is_none()
                {
                    if self.stats_probe_retries < 100 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("detail scan after returning to skills timed out");
                }
                let result = app
                    .learning_skills
                    .detail
                    .result
                    .clone()
                    .context("detail result missing before card locate test")?;
                let card_index = result
                    .occurrences
                    .iter()
                    .position(|occ| {
                        matches!(
                            &occ.target,
                            OccurrenceTarget::Card { kind, id }
                                if kind == "sentence" && id == "skill-occ-sentence"
                        )
                    })
                    .context("sentence card occurrence missing before locate test")?;
                app.saved_only = true;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OccurrenceLocate(
                        card_index,
                    )),
                    window,
                    cx,
                );
                ensure!(
                    app.page == "flashcard"
                        && !app.saved_only
                        && app.card_filter == "sentence"
                        && app.pending_card_focus.as_deref() == Some("skill-occ-sentence"),
                    "card occurrence locate did not reset saved_only or target the card: page={}, saved_only={}, filter={}, focus={:?}",
                    app.page,
                    app.saved_only,
                    app.card_filter,
                    app.pending_card_focus
                );
                self.note(
                    "card occurrence locate resets saved_only and targets the card",
                    app,
                )?;
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            98 => {
                let mut book = clarora_gpui::learning_skills::SkillBook::load(&app.lib.root)?;
                for (title, summary, pattern) in [
                    (
                        "Iteration exemplar A",
                        "Iteration exemplar summary A",
                        "iteration pattern a",
                    ),
                    (
                        "Iteration exemplar B",
                        "Iteration exemplar summary B",
                        "iteration pattern b",
                    ),
                    (
                        "Iteration exemplar C",
                        "Iteration exemplar summary C",
                        "iteration pattern c",
                    ),
                    (
                        "Iteration exemplar D",
                        "Iteration exemplar summary D",
                        "iteration pattern d",
                    ),
                ] {
                    book = book.upsert(
                        &app.lib.root,
                        &clarora_gpui::learning_skills::Skill {
                            id: String::new(),
                            title: title.into(),
                            summary: summary.into(),
                            examples: vec![format!("{title} example.")],
                            patterns: vec![pattern.into()],
                            sources: vec!["Iteration fixture source".into()],
                            enabled: true,
                        },
                    )?;
                }
                book = book.upsert(
                    &app.lib.root,
                    &clarora_gpui::learning_skills::Skill {
                        id: String::new(),
                        title: "Iteration optimize target".into(),
                        summary: "Original target summary".into(),
                        examples: vec!["Original target example.".into()],
                        patterns: vec!["smoke phrase".into()],
                        sources: vec!["Original source marker".into()],
                        enabled: false,
                    },
                )?;
                let find_id = |book: &clarora_gpui::learning_skills::SkillBook, title: &str| {
                    book.skills()
                        .iter()
                        .find(|skill| skill.title == title)
                        .map(|skill| skill.id.clone())
                        .with_context(|| format!("iteration fixture skill missing: {title}"))
                };
                let mut ids = Vec::new();
                for title in [
                    "Iteration exemplar A",
                    "Iteration exemplar B",
                    "Iteration exemplar C",
                    "Iteration exemplar D",
                ] {
                    ids.push(find_id(&book, title)?);
                }
                let target_id = find_id(&book, "Iteration optimize target")?;
                let responses = vec![
                    serde_json::to_string(&json!([{
                        "title": "Iteration preview draft",
                        "summary": "Iteration preview summary.",
                        "examples": ["Iteration preview example."],
                        "patterns": ["smoke phrase"],
                        "sources": [1]
                    }]))?,
                    serde_json::to_string(&json!({
                        "title": "Optimized target title",
                        "summary": "Optimized target summary",
                        "examples": ["Optimized target example."],
                        "patterns": ["smoke phrase", "optimized phrase"]
                    }))?,
                    serde_json::to_string(&json!({
                        "title": "Optimized target title",
                        "summary": "Optimized target summary",
                        "examples": ["Optimized target example."],
                        "patterns": ["smoke phrase", "optimized phrase"]
                    }))?,
                ];
                let mock = IterationMock::start(responses)?;
                let host = mock.host.clone();
                self.iteration_mock = Some(mock);
                app.lib.set_setting(
                    "ai_config",
                    &json!({
                        "engine": "compatible",
                        "base_url": host,
                        "model": "iteration-ui-fixture"
                    })
                    .to_string(),
                )?;
                app.handle(Action::Page("skills".into()), window, cx);
                ensure!(
                    app.page == "skills",
                    "failed to open skills for iteration probe"
                );
                app.reload_learning_skills();
                for (index, id) in ids.iter().enumerate() {
                    app.handle(
                        Action::Skill(crate::domains::skills::Command::Select(id.clone())),
                        window,
                        cx,
                    );
                    ensure!(
                        app.learning_skills.selected.as_deref() == Some(id.as_str()),
                        "exemplar fixture skill was not selected: {id}"
                    );
                    app.handle(
                        Action::Skill(crate::domains::skills::Command::ToggleExemplar),
                        window,
                        cx,
                    );
                    if index < 3 {
                        ensure!(
                            app.learning_skills.is_exemplar(id),
                            "ToggleExemplar did not enable exemplar {index}: status={:?}",
                            app.status
                        );
                    } else {
                        ensure!(
                            !app.learning_skills.is_exemplar(id)
                                && app.status.contains("最多设置 3 条风格范例，请先取消一条"),
                            "fourth exemplar was not blocked with a friendly message: status={:?}",
                            app.status
                        );
                    }
                }
                let persisted = clarora_gpui::learning_skill_extract::load_exemplar_ids(
                    &Library::open(app.lib.root.clone())?,
                );
                ensure!(
                    persisted == ids[..3],
                    "exemplar selection did not persist or exceeded cap: {persisted:?}",
                );
                self.note(
                    "ToggleExemplar persists selections and blocks the fourth exemplar",
                    app,
                )?;
                self.iteration_ids = ids;
                self.iteration_target_id = Some(target_id);
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            99 => {
                app.chat.history = vec![
                    json!({"role": "user", "content": "reference desk 是什么？"}),
                    json!({"role": "assistant", "content": "reference desk 指图书馆或机构的问询台、服务台。"}),
                ];
                app.learning_skill_generation_start_chat(1, cx)?;
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            100 => {
                if !app.learning_skill_generation.has_pending_drafts() {
                    if self.stats_probe_retries < 200 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "iteration preview extraction timed out: status={:?}",
                        app.status
                    );
                }
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OpenDraftPreview),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skill_generation.is_open(),
                    "preview drafts did not open"
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::ToggleGenerationRules),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skill_generation.rules_open(),
                    "generation rules did not expand in preview"
                );
                let rules = "UI-SMOKE-RULE-MARKER：保持精炼。";
                app.set(crate::InputKey::SkillPromptConstraints, rules, window, cx);
                app.handle(Action::SaveSkillPromptConstraints, window, cx);
                ensure!(
                    clarora_gpui::learning_skill_extract::load_constraints(&app.lib) == rules
                        && app.value(crate::InputKey::SkillPromptConstraints, cx) == rules,
                    "saving generation rules from the overlay did not persist"
                );
                app.set(
                    crate::InputKey::SkillRewriteFeedback,
                    "例句带中文",
                    window,
                    cx,
                );
                ensure!(
                    app.value(crate::InputKey::SkillRewriteFeedback, cx) == "例句带中文",
                    "rewrite feedback input was not set"
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::PromoteFeedbackToRule),
                    window,
                    cx,
                );
                let stored = app
                    .lib
                    .setting(clarora_gpui::learning_skill_extract::CONSTRAINTS_SETTING_KEY)?;
                ensure!(
                    stored == format!("{rules}\n- 例句带中文")
                        && app.value(crate::InputKey::SkillPromptConstraints, cx) == stored
                        && app.status.contains("已加入默认规则"),
                    "promoting feedback to default rules failed: stored={stored:?} status={:?}",
                    app.status
                );
                self.note(
                    "preview generation rules expand/save and feedback promotes into learning_skill_constraints_v1",
                    app,
                )?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::CloseGeneration),
                    window,
                    cx,
                );
                ensure!(
                    !app.learning_skill_generation.is_open()
                        && !app.learning_skill_generation.has_pending_drafts(),
                    "closing preview after rules probe failed"
                );
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            101 => {
                let target = self
                    .iteration_target_id
                    .clone()
                    .context("iteration optimize target missing")?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::Select(target.clone())),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.selected.as_deref() == Some(target.as_str()),
                    "optimize target was not selected"
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OptimizeSelected),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.optimization.is_running_for(&target),
                    "OptimizeSelected did not start a background task: status={:?}",
                    app.status
                );
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            102 => {
                if app.learning_skills.optimization.result.is_none() {
                    if !app.learning_skills.optimization.error.is_empty() {
                        anyhow::bail!(
                            "iteration optimization failed: {}",
                            app.learning_skills.optimization.error
                        );
                    }
                    if self.stats_probe_retries < 300 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "iteration optimization timed out: running={}, target={:?}, status={:?}",
                        app.learning_skills.optimization.is_running(),
                        app.learning_skills.optimization.target_id,
                        app.status
                    );
                }
                let target = self
                    .iteration_target_id
                    .clone()
                    .context("iteration optimize target missing")?;
                let proposed = app
                    .learning_skills
                    .optimization
                    .result
                    .clone()
                    .context("optimization result missing")?;
                ensure!(
                    proposed.id == target
                        && proposed.title == "Optimized target title"
                        && proposed.summary == "Optimized target summary"
                        && proposed.sources == ["Original source marker"]
                        && !proposed.enabled
                        && app.learning_skills.optimization.target_id.as_deref()
                            == Some(target.as_str()),
                    "optimization proposal mismatch: {proposed:?}"
                );
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            103 => {
                self.note(
                    "skill detail renders optimization old/new comparison before confirmation",
                    app,
                )?;
                let target = self
                    .iteration_target_id
                    .clone()
                    .context("iteration optimize target missing")?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::DiscardOptimization),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.optimization.result.is_none()
                        && app.learning_skills.optimization.target_id.is_none(),
                    "discarding optimization left preview state behind"
                );
                let original = app
                    .learning_skills
                    .book
                    .skills()
                    .iter()
                    .find(|skill| skill.id == target)
                    .cloned()
                    .context("optimize target disappeared after discard")?;
                ensure!(
                    original.title == "Iteration optimize target"
                        && original.summary == "Original target summary"
                        && original.examples == ["Original target example."]
                        && original.patterns == ["smoke phrase"]
                        && !original.enabled
                        && original.sources == ["Original source marker"],
                    "discarding optimization modified the original Skill: {original:?}"
                );
                self.note(
                    "discarding optimization leaves the original Skill untouched",
                    app,
                )?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OptimizeSelected),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.optimization.is_running_for(&target),
                    "second OptimizeSelected did not start"
                );
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            104 => {
                if app.learning_skills.optimization.result.is_none() {
                    if !app.learning_skills.optimization.error.is_empty() {
                        anyhow::bail!(
                            "second iteration optimization failed: {}",
                            app.learning_skills.optimization.error
                        );
                    }
                    if self.stats_probe_retries < 300 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("second iteration optimization timed out");
                }
                let target = self
                    .iteration_target_id
                    .clone()
                    .context("iteration optimize target missing")?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::AcceptOptimization),
                    window,
                    cx,
                );
                let saved = app
                    .learning_skills
                    .book
                    .skills()
                    .iter()
                    .find(|skill| skill.id == target)
                    .cloned()
                    .context("optimize target missing after accept")?;
                ensure!(
                    saved.id == target
                        && saved.title == "Optimized target title"
                        && saved.summary == "Optimized target summary"
                        && saved.examples == ["Optimized target example."]
                        && saved.patterns == ["smoke phrase", "optimized phrase"]
                        && !saved.enabled
                        && saved.sources == ["Original source marker"]
                        && app.learning_skills.optimization.result.is_none()
                        && app.learning_skills.optimization.target_id.is_none()
                        && app.learning_skills.notice.contains("已采纳优化"),
                    "accepting optimization did not write back safely: skill={saved:?}, notice={:?}",
                    app.learning_skills.notice
                );
                self.note(
                    "accepting optimization writes back while preserving id/enabled/sources",
                    app,
                )?;
                self.stats_probe_retries = 0;
                self.advance();
                Self::draw(window, cx);
                return Ok(false);
            }
            105 => {
                if let Some(mock) = self.iteration_mock.take() {
                    let count = mock.finish()?;
                    ensure!(
                        count == 3,
                        "iteration UI mock received unexpected request count: {count}"
                    );
                }
                self.report(Some(true), None)?;
                self.finished = true;
                return Ok(true);
            }
            _ => {
                self.report(Some(true), None)?;
                self.finished = true;
                return Ok(true);
            }
        }
        Ok(false)
    }
    fn step_focus_calendar_dst(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        let mode = self.dst_mode.clone().context("DST probe mode missing")?;
        match self.stage {
            200 => {
                if !app.cards_ready() {
                    return Ok(false);
                }
                window.resize(size(px(700.), px(1500.)));
                app.navigation_open = true;
                reset_calendar_probe_bounds();
                app.stats.calendar_days = 7;
                app.stats.day.clear();
                app.stats.hour = None;
                app.stats.focus_block = None;
                app.stats.calendar_keyboard = None;
                *app.stats.calendar_reveal_key.borrow_mut() = String::new();
                app.stats.calendar_scroll.set_offset(point(px(0.), px(0.)));
                app.handle(Action::Page("stats".into()), window, cx);
                ensure!(app.page == "stats", "failed to open stats for DST probe");
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            201 => {
                let ready = app.stats_loaded()
                    && !app.stats_loading()
                    && calendar_probe_bounds("cal-track-5").is_some()
                    && match mode.as_str() {
                        "fall" => {
                            calendar_probe_bounds("cal-block-5-0-0").is_some()
                                && calendar_probe_bounds("cal-block-5-3-0").is_some()
                                && calendar_probe_bounds("cal-block-5-4-0").is_some()
                        }
                        "spring" => {
                            calendar_probe_bounds("cal-block-5-3-0").is_some()
                                && calendar_probe_bounds("cal-block-5-3-1").is_some()
                        }
                        _ => false,
                    };
                if !ready {
                    if self.stats_probe_retries < 60 {
                        self.stats_probe_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "DST calendar fixtures did not render: mode={mode}, page={}, loaded={}, loading={}, viewport={:?}, keys={:?}",
                        app.page,
                        app.stats_loaded(),
                        app.stats_loading(),
                        window.viewport_size(),
                        calendar_probe_keys()
                    );
                }
                let yesterday = (clarora_gpui::data::current_study_date()
                    - chrono::Duration::days(1))
                .format("%Y-%m-%d")
                .to_string();
                let (day_start, day_end) = clarora_gpui::focus_periods::day_bounds(&yesterday)
                    .context("DST study-day bounds missing")?;
                let day_hours = (day_end - day_start) / 3_600_000;
                let segments = clarora_gpui::focus_periods::parse(&app.data.focus_segments);
                let hours = clarora_gpui::focus_periods::hourly_focus(
                    &segments,
                    &yesterday,
                    focus_timer::now_ms(),
                );
                let track = probe_calendar_bounds("cal-track-5")?;
                let track_y = f32::from(track.origin.y);
                let body_height = f32::from(track.size.height);
                match mode.as_str() {
                    "fall" => {
                        ensure!(
                            day_hours == 25
                                && hours[21].duration_ms == 2 * 3_600_000
                                && hours[21].focus_ms == 40 * 60_000,
                            "fall-back study day did not expose the repeated hour: hours={day_hours}, duration={}, focus={}",
                            hours[21].duration_ms,
                            hours[21].focus_ms
                        );
                        let first = probe_calendar_bounds("cal-block-5-3-0")?;
                        let second = probe_calendar_bounds("cal-block-5-4-0")?;
                        let long = probe_calendar_bounds("cal-block-5-0-0")?;
                        let first_width = f32::from(first.size.width);
                        let long_width = f32::from(long.size.width);
                        let expected_top = track_y + (1270. / 1440.) * body_height
                            - ((12. - (20. / 1440.) * body_height) / 2.).max(0.);
                        let gap_x =
                            f32::from(second.origin.x) - (f32::from(first.origin.x) + first_width);
                        ensure!(
                            (f32::from(first.origin.y) - expected_top).abs() <= 1.5
                                && (f32::from(second.origin.y) - f32::from(first.origin.y)).abs()
                                    <= 0.75
                                && first_width > 0.4 * long_width
                                && first_width < 0.65 * long_width
                                && (f32::from(second.size.width) - first_width).abs() <= 1.0
                                && f32::from(second.origin.x)
                                    > f32::from(first.origin.x) + first_width - 0.5
                                && gap_x >= 1.0,
                            "fall-back repeated blocks did not split into two lanes at the same wall time: first={first:?}, second={second:?}, long={long:?}, expected_top={expected_top}"
                        );
                        self.note_with_details(
                            "DST fall-back native calendar renders repeated hour in two half-lanes",
                            app,
                            json!({
                                "day_hours": day_hours,
                                "repeated_hour_duration_ms": hours[21].duration_ms,
                                "repeated_hour_focus_ms": hours[21].focus_ms,
                                "first_top": f32::from(first.origin.y),
                                "second_top": f32::from(second.origin.y),
                                "first_x": f32::from(first.origin.x),
                                "second_x": f32::from(second.origin.x),
                                "lane_width": first_width,
                                "full_width": long_width,
                                "lane_gap": gap_x
                            }),
                        )?;
                    }
                    "spring" => {
                        ensure!(
                            day_hours == 23 && hours[22].duration_ms == 0,
                            "spring-forward study day did not skip the missing hour: hours={day_hours}, duration={}",
                            hours[22].duration_ms
                        );
                        let piece0 = probe_calendar_bounds("cal-block-5-3-0")?;
                        let piece1 = probe_calendar_bounds("cal-block-5-3-1")?;
                        let expected0 = track_y + (1290. / 1440.) * body_height
                            - ((12. - (30. / 1440.) * body_height) / 2.).max(0.);
                        let expected1 = track_y + (1380. / 1440.) * body_height
                            - ((12. - (30. / 1440.) * body_height) / 2.).max(0.);
                        let piece0_bottom = piece0.origin.y + piece0.size.height;
                        let gap_y = piece1.origin.y - piece0_bottom;
                        ensure!(
                            (f32::from(piece0.origin.y) - expected0).abs() <= 1.5
                                && (f32::from(piece1.origin.y) - expected1).abs() <= 1.5
                                && gap_y >= px(16.),
                            "spring-forward block did not split across the skipped hour: piece0={piece0:?}, piece1={piece1:?}, expected0={expected0}, expected1={expected1}, gap={gap_y:?}"
                        );
                        self.note_with_details(
                            "DST spring-forward native calendar splits a crossing block around the skipped hour",
                            app,
                            json!({
                                "day_hours": day_hours,
                                "skipped_hour_duration_ms": hours[22].duration_ms,
                                "piece0_top": f32::from(piece0.origin.y),
                                "piece1_top": f32::from(piece1.origin.y),
                                "gap_px": f32::from(gap_y)
                            }),
                        )?;
                    }
                    _ => anyhow::bail!("unsupported DST probe mode: {mode}"),
                }
                self.report(Some(true), None)?;
                self.finished = true;
                Ok(true)
            }
            _ => {
                self.report(Some(true), None)?;
                self.finished = true;
                Ok(true)
            }
        }
    }
}
impl diagnostics::Probe for Probe {
    fn tick(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        self.step(app, window, cx)
    }
    fn failed(&mut self, error: String) -> Result<()> {
        self.report(Some(false), Some(error))
    }
    fn completed(&mut self) -> Result<()> {
        ensure!(self.finished, "UI smoke finished without a passing report");
        Ok(())
    }
}
