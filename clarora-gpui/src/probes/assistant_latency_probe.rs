//! Hidden native input/layout benchmark with synthetic history and isolated SQLite.
//! Timing is diagnostic, not a physical-keyboard/visible-frame SLA.
//! Conversation directory/sticky acceptance plan:
//! 1. Keep the strict cached-typing stage, but absorb the initial mount/delayed
//!    geometry render with two unchanged draws after the first paste, before
//!    recording the build snapshot for timed input.
//! 2. In conversation mode verify wide/rail TOC geometry, titles, real-coordinate
//!    first/last item clicks, real-window wheel scrolling with active highlight
//!    and pinned sticky-header geometry, streaming anchor preservation, and
//!    responsive mode return through wide -> rail -> popup -> wide.
use crate::*;
use clarora_gpui::chat_store;
use std::{cell::RefCell, rc::Rc};
const SESSION: &str = "assistant-latency-session";
const PASTE: &str =
    "请解释这些句型，并保留中文、标点与 emoji 🌱。\n粘贴后继续输入，检查文字是否完整。\n";
const KEYS: usize = 24;
struct TocStructure {
    panel: Bounds<Pixels>,
    reading: Bounds<Pixels>,
}
struct ConversationLayout {
    rows: usize,
    cards: usize,
    gaps: usize,
}
fn fixture() -> String {
    let mut text = String::from("# Native assistant latency fixture\n\n");
    let mut i = 0;
    while text.len() < 36_000 {
        text.push_str(&format!("## {}. 句首评注与后置修饰\n\n- **As shown in the chart**, sales increased. 正如图表所示，销量上升。\n- **As mentioned above**, the deadline is Friday. 如上所述，截止日期是周五。\n- The results **as reported by the committee** were encouraging. 委员会报告的结果令人鼓舞。\n\n| Expression | Meaning | Example |\n| --- | --- | --- |\n| as expected | 正如预料 | As expected, it was crowded. |\n| as planned | 按计划 | We will meet at noon. |\n\n",i+1));
        i += 1;
    }
    text
}
fn previous_answer_fixture() -> String {
    let mut text = String::from("# Previous turn fixture\n\n");
    for i in 1..=20 {
        text.push_str(&format!(
            "Paragraph {i}: In the previous exchange, the assistant explains how fronted evaluations and trailing modifiers work across short examples, with enough surrounding words to wrap naturally inside the conversation reading column while preserving the original second-turn fixture.\n\n"
        ));
    }
    text
}
pub(crate) fn prepare(out: &Path) -> Result<Library> {
    let lib = ui_controller_probe::prepare(out)?;
    let body = fixture();
    fs::write(out.join("history-fixture.md"), &body)?;
    chat_store::save(
        &lib,
        SESSION,
        clarora_gpui::assistant::CONTEXT,
        "Latency fixture",
        &[
            json!({"role":"user","content":"请解释 as 引导的表达。"}),
            json!({"role":"assistant","content":body}),
        ],
    )?;
    lib.set_setting("assistant_open", "true")?;
    lib.set_setting("floating_window_open", "false")?;
    Ok(lib)
}
#[derive(Clone)]
enum Edit {
    Key(String),
    Frame,
}
pub(crate) struct Probe {
    out: PathBuf,
    start: Instant,
    stage: u8,
    cases: Vec<Value>,
    samples: Rc<RefCell<Vec<Value>>>,
    requested: usize,
    typed: usize,
    typing_builds: u64,
    replace_builds: u64,
    replacement_frames: u8,
    empty_typed: usize,
    empty_warmups: u8,
    empty_builds: u64,
    clipboard: Option<ClipboardItem>,
    clipboard_touched: bool,
    flush: Option<mpsc::Receiver<std::result::Result<(), String>>>,
    view_clicked: Option<Instant>,
    wait_until: Option<Instant>,
    settle_initial_builds: u64,
    settle_last_builds: u64,
    settle_frames: u8,
    settle_stable: u8,
    settle_value: String,
    settle_bounds: Option<[u32; 4]>,
    saved_anchor: Option<(usize, Pixels)>,
    saved_sticky: Option<Bounds<Pixels>>,
    original_viewport: Size<Pixels>,
    geometry_wait_started: Option<Instant>,
}
impl Probe {
    pub(crate) fn new(out: &Path) -> Self {
        Self {
            out: out.into(),
            start: Instant::now(),
            stage: 0,
            cases: vec![],
            samples: Default::default(),
            requested: 0,
            typed: 0,
            typing_builds: 0,
            replace_builds: 0,
            replacement_frames: 0,
            empty_typed: 0,
            empty_warmups: 0,
            empty_builds: 0,
            clipboard: None,
            clipboard_touched: false,
            flush: None,
            view_clicked: None,
            wait_until: None,
            settle_initial_builds: 0,
            settle_last_builds: 0,
            settle_frames: 0,
            settle_stable: 0,
            settle_value: String::new(),
            settle_bounds: None,
            saved_anchor: None,
            saved_sticky: None,
            original_viewport: size(px(0.), px(0.)),
            geometry_wait_started: None,
        }
    }
    fn sample(
        &mut self,
        label: &str,
        edit: Edit,
        app: &AppView,
        window: &Window,
        cx: &mut Context<AppView>,
    ) {
        let handle = window.window_handle();
        let samples = self.samples.clone();
        let label = label.to_string();
        let input = app.inputs.textarea(crate::InputKey::Question).clone();
        let builds = app.assistant.debug_history_builds.clone();
        self.requested += 1;
        cx.defer(move|cx|{let _=handle.update(cx,|_,window,cx|{
            let before=builds.get();let began=Instant::now();
            if let Edit::Key(ref key)=edit {window.dispatch_keystroke(Keystroke::parse_with_os(key, cx.platform_info().os).expect("diagnostic keystroke"),cx);}
            let edit_us=began.elapsed().as_micros() as u64;let draw=Instant::now();
            window.draw(cx).clear(cx);
            let draw_us=draw.elapsed().as_micros() as u64;
            samples.borrow_mut().push(json!({"operation":label,"edit_us":edit_us,"draw_us":draw_us,"total_us":began.elapsed().as_micros() as u64,"history_builds_before":before,"history_builds_after":builds.get(),"editor_bytes":input.read(cx).value().len()}));
        });});
    }
    fn clipboard_restore(&mut self, cx: &mut App) {
        if self.clipboard_touched {
            cx.write_to_clipboard(
                self.clipboard
                    .clone()
                    .unwrap_or_else(|| ClipboardItem::new_string(String::new())),
            );
            self.clipboard_touched = false;
        }
    }
    fn note(&mut self, name: &str, details: Value) {
        self.cases
            .push(json!({"case":name,"passed":true,"details":details}));
    }
    fn click_answer_view(
        &mut self,
        app: &AppView,
        conversation: bool,
        window: &Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        let controls = app
            .assistant
            .history_view
            .as_ref()
            .context("history view")?
            .read(cx)
            .mode_bounds()
            .context("answer view controls not laid out")?;
        let at = controls[usize::from(conversation)].center();
        native_probe_input::send(
            window,
            cx,
            vec![
                native_probe_input::MouseEvent::Down(at),
                native_probe_input::MouseEvent::Up(at),
            ],
        )?;
        self.view_clicked = Some(Instant::now());
        Ok(())
    }
    fn conversation_layout(app: &AppView, window: &Window, cx: &App) -> Result<ConversationLayout> {
        let viewport = window.viewport_size();
        let history = app
            .assistant
            .history_view
            .as_ref()
            .context("history view")?;
        let rows = history.read(cx).conversation_row_bounds();
        let mut cards: Vec<(usize, Bounds<Pixels>)> = Vec::new();
        for (index, children) in rows.iter().enumerate() {
            if children.is_empty() {
                continue;
            }
            ensure!(
                children.len() == 1,
                "conversation turn {index} should paint exactly one card without a legacy divider: {children:?}"
            );
            let card = children[0];
            ensure!(
                card.size.width > px(200.)
                    && card.size.height > px(80.)
                    && card.left() >= px(0.)
                    && card.right() <= viewport.width + px(1.),
                "conversation card {index} has an unusable size: {card:?}, viewport={viewport:?}"
            );
            cards.push((index, card));
        }
        cards.sort_by_key(|(_, bounds)| bounds.top());
        let mut gaps = 0usize;
        for pair in cards.windows(2) {
            ensure!(
                pair[0].0 < pair[1].0,
                "conversation cards painted out of turn order: {:?} above {:?}",
                pair[0],
                pair[1]
            );
            let gap = f32::from(pair[1].1.top()) - f32::from(pair[0].1.bottom());
            ensure!(
                (1. ..=48.).contains(&gap),
                "conversation turn cards have an unusable gap: {:?} then {:?}, gap={gap}",
                pair[0],
                pair[1]
            );
            gaps += 1;
        }
        for turn_number in 1..=rows.len() {
            let Some(answer) = history.read(cx).answer_bounds_for_turn(turn_number) else {
                continue;
            };
            ensure!(
                cards.iter().any(|(_, card)| {
                    answer.left() >= card.left() - px(1.)
                        && answer.right() <= card.right() + px(1.)
                        && answer.top() >= card.top() - px(1.)
                        && answer.bottom() <= card.bottom() + px(1.)
                }),
                "conversation turn {turn_number} answer bounds {answer:?} overflow their card: {cards:?}"
            );
        }
        Ok(ConversationLayout {
            rows: rows.len(),
            cards: cards.len(),
            gaps,
        })
    }
    fn history_bounds_signature(app: &AppView, cx: &App) -> Option<[u32; 4]> {
        let bounds = app
            .assistant
            .history_view
            .as_ref()?
            .read(cx)
            .answer_bounds()?;
        Some([
            f32::from(bounds.left()).to_bits(),
            f32::from(bounds.top()).to_bits(),
            f32::from(bounds.right()).to_bits(),
            f32::from(bounds.bottom()).to_bits(),
        ])
    }
    fn reading_bounds(app: &AppView, cx: &App) -> Result<Bounds<Pixels>> {
        app.assistant
            .history_view
            .as_ref()
            .context("history view")?
            .read(cx)
            .toc_reading_bounds()
            .context("TOC reading bounds not laid out")
    }
    fn toc_item(app: &AppView, cx: &App, index: usize) -> Result<Bounds<Pixels>> {
        app.assistant
            .history_view
            .as_ref()
            .context("history view")?
            .read(cx)
            .toc_item_bounds()
            .get(index)
            .copied()
            .with_context(|| format!("TOC item {index} bounds missing"))
    }
    fn wait_after_action(
        &mut self,
        ms: u64,
        label: &'static str,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        let Some(started) = self.wait_until else {
            return Ok(true);
        };
        if started.elapsed() < Duration::from_millis(ms) {
            return Ok(false);
        }
        self.wait_until = None;
        self.sample(label, Edit::Frame, app, window, cx);
        Ok(false)
    }
    fn click_toc_item(
        &mut self,
        app: &AppView,
        index: usize,
        window: &Window,
        cx: &mut Context<AppView>,
    ) -> Result<Bounds<Pixels>> {
        let bounds = Self::toc_item(app, cx, index)?;
        let viewport = window.viewport_size();
        let center = bounds.center();
        ensure!(
            bounds.size.width > px(12.)
                && bounds.size.height > px(12.)
                && center.x >= px(0.)
                && center.x <= viewport.width
                && center.y >= px(0.)
                && center.y <= viewport.height,
            "TOC item {index} has unusable click bounds: {bounds:?}, viewport={viewport:?}"
        );
        native_probe_input::send(
            window,
            cx,
            vec![
                native_probe_input::MouseEvent::Down(center),
                native_probe_input::MouseEvent::Up(center),
            ],
        )?;
        self.wait_until = Some(Instant::now());
        Ok(bounds)
    }
    fn scroll_reading(
        app: &AppView,
        window: &Window,
        cx: &mut Context<AppView>,
        delta: Point<Pixels>,
    ) -> Result<()> {
        let position = Self::reading_bounds(app, cx)?.center();
        let handle = window.window_handle();
        cx.defer(move |cx| {
            let _ = handle.update(cx, move |_, window, cx| {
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
                window.draw(cx).clear(cx);
            });
        });
        Ok(())
    }
    fn scroll_popup_to_top(
        app: &AppView,
        window: &Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        let position = {
            let history = app
                .assistant
                .history_view
                .as_ref()
                .context("history view")?
                .read(cx);
            history
                .toc_popup_bounds()
                .context("popup bounds missing before scroll")?
                .center()
        };
        let handle = window.window_handle();
        cx.defer(move |cx| {
            let _ = handle.update(cx, move |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position,
                        delta: ScrollDelta::Pixels(point(px(0.), px(10_000.))),
                        modifiers: Modifiers::default(),
                        touch_phase: TouchPhase::Moved,
                        source: ScrollSource::Pointer,
                    }),
                    cx,
                );
                window.draw(cx).clear(cx);
            });
        });
        Ok(())
    }
    fn check_toc_structure(
        app: &AppView,
        window: &Window,
        cx: &App,
        mode: u8,
        turns: usize,
    ) -> Result<TocStructure> {
        let (actual, panel, reading, popup_open, items) = {
            let history = app
                .assistant
                .history_view
                .as_ref()
                .context("history view")?
                .read(cx);
            (
                history.toc_mode(),
                history.toc_panel_bounds(),
                history.toc_reading_bounds(),
                history.toc_popup_open(),
                history.toc_item_bounds(),
            )
        };
        ensure!(actual == mode, "expected TOC mode {mode}, got {actual}");
        ensure!(!popup_open, "popup stayed open in TOC mode {mode}");
        let panel = panel.with_context(|| format!("TOC panel bounds missing in mode {mode}"))?;
        let reading = reading.context("TOC reading bounds missing")?;
        let viewport = window.viewport_size();
        ensure!(
            panel.size.width > px(30.)
                && panel.size.height > px(120.)
                && reading.size.width > px(200.)
                && reading.size.height > px(120.)
                && panel.left() >= px(-1.)
                && panel.right() <= viewport.width + px(1.)
                && reading.left() >= panel.right() - px(1.)
                && reading.right() <= viewport.width + px(1.),
            "TOC mode {mode} has invalid panel/reading geometry: panel={panel:?}, reading={reading:?}, viewport={viewport:?}"
        );
        ensure!(
            items.len() == turns,
            "TOC mode {mode} laid out {} items for {turns} turns",
            items.len()
        );
        for (index, item) in items.iter().enumerate() {
            ensure!(
                item.size.width > px(10.)
                    && item.size.height > px(10.)
                    && item.left() >= panel.left() - px(1.)
                    && item.right() <= panel.right() + px(1.)
                    && item.top() >= panel.top() - px(1.)
                    && item.bottom() <= panel.bottom() + px(1.),
                "TOC item {index} escapes panel in mode {mode}: item={item:?}, panel={panel:?}"
            );
            if let Some(next) = items.get(index + 1) {
                ensure!(
                    item.bottom() <= next.top() + px(1.),
                    "TOC items {index} and {} overlap: {item:?}, {next:?}",
                    index + 1
                );
            }
        }
        Ok(TocStructure { panel, reading })
    }
    fn first_turn_geometry_ready(
        &mut self,
        label: &'static str,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        let row = app.assistant.conversation_list.bounds_for_item(0);
        let (card, answer) = {
            let history = app
                .assistant
                .history_view
                .as_ref()
                .context("history view")?
                .read(cx);
            let card = history
                .conversation_row_bounds()
                .first()
                .and_then(|children| children.first().copied());
            (card, history.answer_bounds_for_turn(1))
        };
        let ready = card.is_some_and(|bounds| bounds.size.height > px(650.))
            && answer.is_some_and(|bounds| bounds.size.height > px(500.));
        if ready {
            self.geometry_wait_started = None;
            return Ok(true);
        }
        let started = *self.geometry_wait_started.get_or_insert_with(Instant::now);
        ensure!(
            started.elapsed() < Duration::from_secs(5),
            "first-turn geometry did not settle: row={row:?} card={card:?} answer={answer:?}"
        );
        self.sample(label, Edit::Frame, app, window, cx);
        Ok(false)
    }
    fn check_pinned_sticky(
        app: &AppView,
        cx: &App,
        reading: Bounds<Pixels>,
    ) -> Result<Bounds<Pixels>> {
        let (visible, sticky) = {
            let history = app
                .assistant
                .history_view
                .as_ref()
                .context("history view")?
                .read(cx);
            (history.toc_sticky_visible(), history.toc_sticky_bounds())
        };
        ensure!(
            visible,
            "sticky conversation header is not visible after scrolling"
        );
        let sticky = sticky.context("sticky conversation header bounds missing")?;
        ensure!(
            sticky.size.width > px(120.)
                && sticky.size.height > px(30.)
                && sticky.size.height < px(80.)
                && sticky.left() >= reading.left() - px(1.)
                && sticky.right() <= reading.right() + px(1.)
                && sticky.top() >= reading.top() - px(1.)
                && sticky.bottom() <= reading.bottom() + px(1.),
            "sticky header escapes reading bounds: sticky={sticky:?}, reading={reading:?}"
        );
        ensure!(
            (f32::from(sticky.top()) - f32::from(reading.top())).abs() <= 2.
                && (f32::from(sticky.left()) - f32::from(reading.left())).abs() <= 2.,
            "sticky header is not pinned to the reading top: sticky={sticky:?}, reading={reading:?}"
        );
        Ok(sticky)
    }

    fn report(&self, passed: bool, error: Option<String>) -> Result<()> {
        let samples = self.samples.borrow();
        let typing = samples
            .iter()
            .filter(|s| s["operation"] == "short_key")
            .collect::<Vec<_>>();
        let mut times = typing
            .iter()
            .filter_map(|s| s["total_us"].as_u64())
            .collect::<Vec<_>>();
        times.sort_unstable();
        let metric = |p: f64| {
            times
                .get(((times.len().saturating_sub(1) as f64) * p).round() as usize)
                .copied()
        };
        let mut empty_times = samples
            .iter()
            .filter(|s| s["operation"] == "empty_history_key")
            .filter_map(|s| s["total_us"].as_u64())
            .collect::<Vec<_>>();
        empty_times.sort_unstable();
        let empty_metric = |p: f64| {
            empty_times
                .get(((empty_times.len().saturating_sub(1) as f64) * p).round() as usize)
                .copied()
        };
        fs::write(
            self.out.join("assistant-latency-report.json"),
            serde_json::to_vec_pretty(
                &json!({"passed":passed,"stage":self.stage,"error":error,"elapsed_ms":self.start.elapsed().as_millis(),"cases":self.cases,"samples":*samples,"typing_total_us":{"p50":metric(0.5),"p95":metric(0.95),"max":times.last()},"empty_history_typing_total_us":{"p50":empty_metric(0.5),"p95":empty_metric(0.95),"max":empty_times.last()},"hidden_native_window":true,"physical_input_verified":false,"measures_window_draw_not_physical_presentation":true,"absolute_latency_threshold_enforced":false,"require_cached_history":std::env::var("CLARORA_ASSISTANT_LATENCY_REQUIRE_CACHED").as_deref()==Ok("1")}),
            )?,
        )?;
        Ok(())
    }
    fn step(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        ensure!(
            self.start.elapsed() < Duration::from_secs(150),
            "assistant latency timeout stage {}: {}",
            self.stage,
            app.status
        );
        if self.samples.borrow().len() < self.requested {
            return Ok(false);
        }
        if let Some(clicked) = self.view_clicked {
            // The native helper delivers down/up asynchronously.
            if clicked.elapsed() < Duration::from_millis(120) {
                return Ok(false);
            }
            self.view_clicked = None;
            self.sample("answer_view_after_click", Edit::Frame, app, window, cx);
            return Ok(false);
        }
        match self.stage {
            0 => {
                app.open_assistant(window, cx);
                self.stage = 1;
            }
            1 => {
                if app.chat.is_loading()
                    || app.chat.context != clarora_gpui::assistant::CONTEXT
                    || app.chat.id != SESSION
                {
                    return Ok(false);
                }
                ensure!(
                    app.chat.history.len() == 2
                        && app.chat.history[1]["content"]
                            .as_str()
                            .is_some_and(|s| s.len() >= 36_000),
                    "long history fixture not loaded"
                );
                app.set(crate::InputKey::Question, "", window, cx);
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |input, cx| input.focus(window, cx));
                self.clipboard = cx.read_from_clipboard();
                self.clipboard_touched = true;
                cx.write_to_clipboard(ClipboardItem::new_string(PASTE.into()));
                self.sample("warm_history", Edit::Frame, app, window, cx);
                self.stage = 2;
            }
            2 => {
                self.sample(
                    "chinese_paste",
                    Edit::Key(
                        if cfg!(target_os = "macos") {
                            "cmd-v"
                        } else {
                            "ctrl-v"
                        }
                        .into(),
                    ),
                    app,
                    window,
                    cx,
                );
                self.stage = 3;
            }
            3 => {
                ensure!(
                    app.value(crate::InputKey::Question, cx) == PASTE,
                    "Chinese paste changed input text"
                );
                if self.settle_frames == 0 {
                    self.note(
                        "Chinese clipboard paste preserves Unicode and newlines",
                        json!({"bytes":PASTE.len()}),
                    );
                    self.settle_initial_builds = app.assistant.debug_history_builds.get();
                    self.settle_last_builds = self.settle_initial_builds;
                    self.settle_value = PASTE.into();
                    self.settle_bounds = Self::history_bounds_signature(app, cx);
                    self.settle_frames = 1;
                    self.settle_stable = 0;
                    self.sample("paste_settle", Edit::Frame, app, window, cx);
                    return Ok(false);
                }
                let builds = app.assistant.debug_history_builds.get();
                let value = app.value(crate::InputKey::Question, cx);
                let bounds = Self::history_bounds_signature(app, cx);
                if builds == self.settle_last_builds
                    && value == self.settle_value
                    && bounds == self.settle_bounds
                {
                    self.settle_stable += 1;
                } else {
                    self.settle_stable = 0;
                    self.settle_last_builds = builds;
                    self.settle_value = value.clone();
                    self.settle_bounds = bounds;
                }
                ensure!(value == PASTE, "paste settle changed input text");
                if self.settle_stable < 2 && self.settle_frames < 12 {
                    self.settle_frames += 1;
                    self.sample("paste_settle", Edit::Frame, app, window, cx);
                    return Ok(false);
                }
                ensure!(
                    self.settle_stable >= 2,
                    "paste geometry did not reach two unchanged draws: frames={}, builds={}",
                    self.settle_frames,
                    builds.saturating_sub(self.settle_initial_builds)
                );
                let settle_rebuilds = builds.saturating_sub(self.settle_initial_builds);
                self.typing_builds = builds;
                self.note(
                    "paste geometry settles before timed input without relaxing cached history assertions",
                    json!({"draws":self.settle_frames,"history_build_delta":settle_rebuilds}),
                );
                self.stage = 4;
            }
            4 => {
                if self.typed < KEYS {
                    self.sample("short_key", Edit::Key("s".into()), app, window, cx);
                    self.typed += 1;
                    return Ok(false);
                }
                let expected = format!("{PASTE}{}", "s".repeat(KEYS));
                ensure!(
                    app.value(crate::InputKey::Question, cx) == expected,
                    "short keystrokes were lost or reordered"
                );
                let delta = app
                    .assistant
                    .debug_history_builds
                    .get()
                    .saturating_sub(self.typing_builds);
                if std::env::var("CLARORA_ASSISTANT_LATENCY_REQUIRE_CACHED").as_deref() == Ok("1") {
                    ensure!(
                        delta == 0,
                        "editing rebuilt unchanged history {delta} times"
                    );
                }
                self.note(
                    "short key sequence preserves text and records latency/history rebuilds",
                    json!({"keys":KEYS,"history_build_delta":delta}),
                );
                self.sample(
                    "select_all",
                    Edit::Key(
                        if cfg!(target_os = "macos") {
                            "cmd-a"
                        } else {
                            "ctrl-a"
                        }
                        .into(),
                    ),
                    app,
                    window,
                    cx,
                );
                self.stage = 5;
            }
            5 => {
                ensure!(
                    app.inputs
                        .textarea(crate::InputKey::Question)
                        .update(cx, |s, cx| s.selected_text_range(false, window, cx))
                        .is_some_and(|r| !r.range.is_empty()),
                    "native select all did not select draft"
                );
                self.sample(
                    "copy_draft",
                    Edit::Key(
                        if cfg!(target_os = "macos") {
                            "cmd-c"
                        } else {
                            "ctrl-c"
                        }
                        .into(),
                    ),
                    app,
                    window,
                    cx,
                );
                self.stage = 6;
            }
            6 => {
                let expected = format!("{PASTE}{}", "s".repeat(KEYS));
                ensure!(
                    cx.read_from_clipboard().and_then(|c| c.text()).as_deref()
                        == Some(expected.as_str()),
                    "native copy lost draft text"
                );
                self.clipboard_restore(cx);
                fs::write(self.out.join("draft-final.txt"), &expected)?;
                self.note(
                    "native selection and copy preserve the complete draft",
                    json!({"bytes":expected.len(),"clipboard_restored":true}),
                );
                self.replace_builds = app.assistant.debug_history_builds.get();
                let original = app.chat.history[1]["content"]
                    .as_str()
                    .context("history")?
                    .to_string();
                let replacement = original.replacen("As shown", "As noted", 1);
                ensure!(
                    original.len() == replacement.len() && original != replacement,
                    "same-length replacement fixture"
                );
                app.chat.history[1]["content"] = json!(replacement.clone());
                cx.notify();
                self.sample(
                    "same_length_history_replacement",
                    Edit::Frame,
                    app,
                    window,
                    cx,
                );
                self.stage = 7;
            }
            7 => {
                if app.assistant.debug_history_builds.get() <= self.replace_builds
                    && self.replacement_frames < 3
                {
                    // Child sync notifications become dirty effects after the
                    // parent's draw; a hidden window needs an explicit next draw.
                    self.replacement_frames += 1;
                    self.sample("history_replacement_followup", Edit::Frame, app, window, cx);
                    return Ok(false);
                }
                ensure!(
                    app.assistant.debug_history_builds.get() > self.replace_builds,
                    "same-length history replacement did not invalidate history view"
                );
                self.note("same-length answer replacement refreshes history rendering",json!({"history_build_delta":app.assistant.debug_history_builds.get()-self.replace_builds}));
                app.chat.history.clear();
                app.chat.output.clear();
                app.chat.reasoning.clear();
                app.set(crate::InputKey::Question, PASTE, window, cx);
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |input, cx| {
                        input.set_cursor_position(
                            gpui_component::input::Position::new(PASTE.lines().count() as u32, 0),
                            window,
                            cx,
                        )
                    });
                cx.notify();
                self.sample("empty_history_warm", Edit::Frame, app, window, cx);
                self.stage = 8;
            }
            8 => {
                if self.empty_warmups == 0 {
                    self.empty_warmups = 1;
                    self.sample("empty_history_warm_followup", Edit::Frame, app, window, cx);
                    return Ok(false);
                }
                if self.empty_typed == 0 {
                    self.empty_builds = app.assistant.debug_history_builds.get();
                }
                if self.empty_typed < KEYS {
                    self.sample("empty_history_key", Edit::Key("s".into()), app, window, cx);
                    self.empty_typed += 1;
                    return Ok(false);
                }
                let expected = format!("{PASTE}{}", "s".repeat(KEYS));
                ensure!(
                    app.value(crate::InputKey::Question, cx) == expected,
                    "empty-history control changed editor contents"
                );
                self.note("empty-history control uses identical editor contents and key sequence",json!({"keys":KEYS,"editor_bytes":expected.len(),"history_build_delta":app.assistant.debug_history_builds.get().saturating_sub(self.empty_builds)}));
                let editor = app.value(crate::InputKey::Question, cx);
                app.chat.observe_draft(&editor);
                self.flush = Some(app.chat.flush_async());
                self.stage = 9;
            }
            9 => {
                let Some(reply) = &self.flush else {
                    anyhow::bail!("flush receiver missing")
                };
                match reply.try_recv() {
                    Ok(result) => result.map_err(anyhow::Error::msg)?,
                    Err(mpsc::TryRecvError::Empty) => return Ok(false),
                    Err(error) => anyhow::bail!("draft flush: {error}"),
                }
                let expected = format!("{PASTE}{}", "s".repeat(KEYS));
                ensure!(
                    app.lib
                        .setting(&format!("chat_draft_{}", clarora_gpui::assistant::CONTEXT))?
                        == expected,
                    "saved draft differs from editor"
                );
                self.note(
                    "asynchronous draft flush saves exact editor contents",
                    json!({"bytes":expected.len()}),
                );
                app.chat.history = vec![
                    json!({"role":"user","content":"Previous question"}),
                    json!({"role":"assistant","content":previous_answer_fixture()}),
                    json!({"role":"user","content":"Current question"}),
                    json!({"role":"assistant","content":fixture()}),
                ];
                app.sync_assistant_history(cx);
                self.sample("current_answer_layout", Edit::Frame, app, window, cx);
                self.stage = 10;
            }
            10 => {
                ensure!(
                    app.assistant.scroll.bounds_for_item(0).is_some()
                        && app.assistant.scroll.bounds_for_item(1).is_none()
                        && app.assistant.scroll.offset().y == px(0.),
                    "default viewport did not isolate the current turn at its start"
                );
                {
                    let history = app
                        .assistant
                        .history_view
                        .as_ref()
                        .context("history view")?
                        .read(cx);
                    ensure!(
                        history.conversation_row_bounds().is_empty()
                            && history.answer_bounds().is_some(),
                        "single-turn view painted conversation rows or lost its answer bounds"
                    );
                }
                self.note(
                    "default viewport isolates the current question and answer",
                    json!({}),
                );
                self.click_answer_view(app, true, window, cx)?;
                self.stage = 11;
            }
            11 => {
                ensure!(
                    app.assistant.conversation_list.item_count() >= 2
                        && app.assistant.conversation_list.logical_scroll_top().item_ix >= 1,
                    "conversation did not open at the latest turn"
                );
                let layout = Self::conversation_layout(app, window, cx)?;
                ensure!(
                    layout.rows >= 2 && layout.cards >= 1,
                    "conversation layout missing ordered turn cards: rows={} cards={} gaps={}",
                    layout.rows,
                    layout.cards,
                    layout.gaps
                );
                self.note(
                    "conversation mode lays out ordered turn cards with measurable gaps and no legacy divider",
                    json!({"rows":layout.rows,"cards":layout.cards,"gaps":layout.gaps}),
                );
                self.click_answer_view(app, false, window, cx)?;
                self.stage = 12;
            }
            12 => {
                ensure!(
                    app.assistant.scroll.bounds_for_item(1).is_none(),
                    "current-answer control did not isolate the turn"
                );
                app.handle(Action::AssistantTurnReference(2), window, cx);
                app.assistant.scroll.set_offset(point(px(0.), px(-150.)));
                self.click_answer_view(app, false, window, cx)?;
                self.stage = 13;
            }
            13 => {
                ensure!(
                    app.assistant.scroll.offset().y == px(0.)
                        && app.assistant.expanded_turn.is_none(),
                    "current-answer control did not return to the start"
                );
                self.note(
                    "native controls switch views and return to the answer start",
                    json!({}),
                );
                self.click_answer_view(app, true, window, cx)?;
                self.stage = 14;
            }
            14 => {
                ensure!(
                    app.assistant.conversation_list.item_count() >= 2,
                    "conversation did not reopen"
                );
                app.assistant.pending = Some(("New question".into(), vec![]));
                app.chat.output = fixture();
                app.chat.begin_request();
                app.sync_assistant_history(cx);
                self.sample("stream_current_answer", Edit::Frame, app, window, cx);
                self.stage = 15;
            }
            15 => {
                ensure!(
                    app.assistant.scroll.bounds_for_item(1).is_none()
                        && app.assistant.scroll.offset().y == px(0.),
                    "new request did not lock onto its own answer"
                );

                app.assistant.scroll.set_offset(point(px(0.), px(-150.)));
                app.chat.output.push_str("\n\nMore streamed text.");
                app.sync_assistant_history(cx);
                self.sample("more_streamed_answer", Edit::Frame, app, window, cx);
                self.stage = 16;
            }
            16 => {
                ensure!(
                    app.assistant.scroll.offset().y == px(-150.),
                    "streaming changed reading position"
                );
                let request = app.chat.current_request().context("streaming request")?;
                app.chat.finish_request(&request);
                app.assistant.pending = None;
                let answer = app.chat.output.clone();
                app.chat.history.extend([
                    json!({"role":"user","content":"New question"}),
                    json!({"role":"assistant","content":answer}),
                ]);
                app.sync_assistant_history(cx);
                self.sample("answer_persisted", Edit::Frame, app, window, cx);
                self.stage = 17;
            }
            17 => {
                ensure!(
                    app.assistant.scroll.offset().y == px(-150.),
                    "completion changed reading position"
                );
                self.note("new request focuses its own answer and keeps scroll through streaming and completion", json!({"offset_px":-150}));
                app.assistant.pending = Some(("Pending conversation question".into(), vec![]));
                app.chat.output = "Pending streamed answer".into();
                app.chat.begin_request();
                app.sync_assistant_history(cx);
                self.click_answer_view(app, true, window, cx)?;
                self.stage = 18;
            }
            18 => {
                ensure!(
                    app.assistant.conversation_list.item_count() >= 4,
                    "pending conversation did not open its full turn list"
                );
                if app.navigation_open {
                    app.handle(Action::Navigation, window, cx);
                    self.wait_until = Some(Instant::now());
                    return Ok(false);
                }
                if self.wait_until.is_some()
                    && !self.wait_after_action(260, "toc_wide_resize_frame", app, window, cx)?
                {
                    return Ok(false);
                }
                if (f32::from(window.viewport_size().width) - 720.).abs() > 2. {
                    window.resize(size(px(720.), px(860.)));
                    self.wait_until = Some(Instant::now());
                    return Ok(false);
                }
                let layout = Self::conversation_layout(app, window, cx)?;
                ensure!(
                    layout.rows >= 4 && layout.cards >= 1,
                    "pending conversation turn lost ordered card layout: rows={} cards={} gaps={}",
                    layout.rows,
                    layout.cards,
                    layout.gaps
                );
                self.note(
                    "pending conversation turn keeps ordered card bounds and gaps without a legacy divider",
                    json!({"rows":layout.rows,"cards":layout.cards,"gaps":layout.gaps}),
                );
                self.stage = 19;
            }
            19 => {
                let structure = Self::check_toc_structure(app, window, cx, 1, 4)?;
                let panel = structure.panel;
                let reading = structure.reading;
                ensure!(
                    panel.size.width > px(120.) && panel.size.width < px(240.),
                    "wide TOC panel has unexpected width: {panel:?}"
                );
                let (titles, active) = {
                    let history = app
                        .assistant
                        .history_view
                        .as_ref()
                        .context("history view")?
                        .read(cx);
                    (history.toc_titles(), history.toc_active_turn())
                };
                let expected = [
                    "Previous question",
                    "Current question",
                    "New question",
                    "Pending conversation question",
                ];
                ensure!(
                    titles.iter().map(String::as_str).collect::<Vec<_>>() == expected,
                    "conversation directory titles drifted: {titles:?}"
                );
                let top = app.assistant.conversation_list.logical_scroll_top();
                ensure!(
                    active == top.item_ix.min(3),
                    "wide TOC active turn {active} disagrees with scroll top {top:?}"
                );
                self.note(
                    "conversation TOC wide geometry and turn titles match history",
                    json!({
                        "mode":1,
                        "turns":titles.len(),
                        "panel_width":f32::from(panel.size.width),
                        "reading_width":f32::from(reading.size.width)
                    }),
                );
                self.stage = 20;
            }
            20 => {
                self.click_toc_item(app, 0, window, cx)?;
                self.stage = 21;
            }
            21 => {
                if !self.wait_after_action(180, "toc_first_frame", app, window, cx)? {
                    return Ok(false);
                }
                let top = app.assistant.conversation_list.logical_scroll_top();
                ensure!(
                    top.item_ix == 0 && f32::from(top.offset_in_item).abs() <= 0.5,
                    "TOC first item click did not land at the first turn start: {top:?}"
                );
                let (active, sticky) = {
                    let history = app
                        .assistant
                        .history_view
                        .as_ref()
                        .context("history view")?
                        .read(cx);
                    (history.toc_active_turn(), history.toc_sticky_visible())
                };
                ensure!(
                    active == 0 && !sticky,
                    "first-turn TOC click left active={active} sticky={sticky}"
                );
                let layout = Self::conversation_layout(app, window, cx)?;
                ensure!(layout.cards >= 1, "first-turn TOC click lost turn cards");
                if !self.first_turn_geometry_ready("toc_first_geometry_wait", app, window, cx)? {
                    return Ok(false);
                }
                self.note(
                    "TOC first item native click returns to the first turn at its exact start",
                    json!({"item":0}),
                );
                Self::scroll_reading(app, window, cx, point(px(0.), px(-300.)))?;
                self.wait_until = Some(Instant::now());
                self.stage = 22;
            }
            22 => {
                if !self.wait_after_action(140, "toc_sticky_scroll_frame", app, window, cx)? {
                    return Ok(false);
                }
                let top = app.assistant.conversation_list.logical_scroll_top();
                ensure!(
                    top.item_ix == 0 && f32::from(top.offset_in_item) > 50.,
                    "real window scroll did not move inside the first turn: {top:?}"
                );
                let active = app
                    .assistant
                    .history_view
                    .as_ref()
                    .context("history view")?
                    .read(cx)
                    .toc_active_turn();
                ensure!(
                    active == 0,
                    "scroll inside first turn changed active turn to {active}"
                );
                let reading = Self::reading_bounds(app, cx)?;
                let sticky = Self::check_pinned_sticky(app, cx, reading)?;
                self.saved_anchor = Some((top.item_ix, top.offset_in_item));
                self.saved_sticky = Some(sticky);
                Self::scroll_reading(app, window, cx, point(px(0.), px(-300.)))?;
                self.wait_until = Some(Instant::now());
                self.stage = 23;
            }
            23 => {
                if !self.wait_after_action(140, "toc_sticky_second_frame", app, window, cx)? {
                    return Ok(false);
                }
                let top = app.assistant.conversation_list.logical_scroll_top();
                let (saved_ix, saved_offset) =
                    self.saved_anchor.context("saved scroll anchor missing")?;
                ensure!(
                    top.item_ix == saved_ix && top.offset_in_item > saved_offset + px(50.),
                    "second real window scroll did not advance: before=({saved_ix}, {saved_offset:?}) after={top:?}"
                );
                let active = app
                    .assistant
                    .history_view
                    .as_ref()
                    .context("history view")?
                    .read(cx)
                    .toc_active_turn();
                ensure!(
                    active == saved_ix,
                    "sticky scroll changed active turn from {saved_ix} to {active}"
                );
                let reading = Self::reading_bounds(app, cx)?;
                let sticky = Self::check_pinned_sticky(app, cx, reading)?;
                let saved = self.saved_sticky.context("saved sticky bounds missing")?;
                ensure!(
                    (f32::from(sticky.top()) - f32::from(saved.top())).abs() <= 1.
                        && (f32::from(sticky.left()) - f32::from(saved.left())).abs() <= 1.,
                    "sticky header moved while scrolling within the turn: before={saved:?} after={sticky:?}"
                );
                let height = app
                    .assistant
                    .conversation_list
                    .bounds_for_item(0)
                    .context("first conversation row bounds missing")?
                    .size
                    .height;
                ensure!(
                    height > px(500.),
                    "first conversation row is not tall enough to scroll through: {height:?}"
                );
                let delta = -(f32::from(height) - f32::from(top.offset_in_item) + 120.);
                Self::scroll_reading(app, window, cx, point(px(0.), px(delta)))?;
                self.wait_until = Some(Instant::now());
                self.stage = 24;
            }
            24 => {
                if !self.wait_after_action(160, "toc_scroll_next_frame", app, window, cx)? {
                    return Ok(false);
                }
                let top = app.assistant.conversation_list.logical_scroll_top();
                ensure!(
                    top.item_ix == 1 && f32::from(top.offset_in_item) > 10.,
                    "real window scroll did not carry into the next turn: {top:?}"
                );
                let active = app
                    .assistant
                    .history_view
                    .as_ref()
                    .context("history view")?
                    .read(cx)
                    .toc_active_turn();
                ensure!(
                    active == 1,
                    "scrolling to the next turn did not update directory highlight: active={active}, top={top:?}"
                );
                let reading = Self::reading_bounds(app, cx)?;
                let sticky = Self::check_pinned_sticky(app, cx, reading)?;
                self.note(
                    "real window scroll updates TOC highlight and pins sticky header geometry",
                    json!({
                        "active_turn":active,
                        "offset_in_item":f32::from(top.offset_in_item),
                        "sticky_top":f32::from(sticky.top()),
                        "reading_top":f32::from(reading.top())
                    }),
                );
                self.click_toc_item(app, 3, window, cx)?;
                self.stage = 25;
            }
            25 => {
                if !self.wait_after_action(180, "toc_last_frame", app, window, cx)? {
                    return Ok(false);
                }
                let top = app.assistant.conversation_list.logical_scroll_top();
                ensure!(
                    top.item_ix == 3 && f32::from(top.offset_in_item).abs() <= 0.5,
                    "TOC last item click did not land at the latest turn start: {top:?}"
                );
                let active = app
                    .assistant
                    .history_view
                    .as_ref()
                    .context("history view")?
                    .read(cx)
                    .toc_active_turn();
                ensure!(
                    active == 3,
                    "TOC last item click did not highlight the latest turn: active={active}"
                );
                self.note(
                    "TOC last item native click jumps to the latest turn and updates highlight",
                    json!({"item":3}),
                );
                Self::scroll_reading(app, window, cx, point(px(0.), px(160.)))?;
                self.wait_until = Some(Instant::now());
                self.stage = 36;
            }
            36 => {
                if !self.wait_after_action(180, "toc_last_wheel_up_frame", app, window, cx)? {
                    return Ok(false);
                }
                let top = app.assistant.conversation_list.logical_scroll_top();
                let count = app.assistant.conversation_list.item_count();
                ensure!(
                    top.item_ix < count,
                    "wheel up after TOC last-item jump snapped to tail: top={top:?} count={count}"
                );
                let active = app
                    .assistant
                    .history_view
                    .as_ref()
                    .context("history view")?
                    .read(cx)
                    .toc_active_turn();
                ensure!(
                    top.item_ix <= 2 && active == top.item_ix && active <= 2,
                    "wheel up after TOC last-item jump did not move to earlier turn: top={top:?} active={active}"
                );
                let reading = Self::reading_bounds(app, cx)?;
                Self::check_pinned_sticky(app, cx, reading)?;
                self.note(
                    "wheel up after TOC last-item jump moves to earlier turn instead of snapping to tail",
                    json!({
                        "item_ix":top.item_ix,
                        "offset_in_item":f32::from(top.offset_in_item),
                        "active_turn":active
                    }),
                );
                self.click_toc_item(app, 0, window, cx)?;
                self.stage = 26;
                return Ok(false);
            }
            26 => {
                if !self.wait_after_action(180, "toc_return_first_frame", app, window, cx)? {
                    return Ok(false);
                }
                let top = app.assistant.conversation_list.logical_scroll_top();
                ensure!(
                    top.item_ix == 0 && f32::from(top.offset_in_item).abs() <= 0.5,
                    "TOC return to first turn failed: {top:?}"
                );
                let (active, sticky) = {
                    let history = app
                        .assistant
                        .history_view
                        .as_ref()
                        .context("history view")?
                        .read(cx);
                    (history.toc_active_turn(), history.toc_sticky_visible())
                };
                ensure!(
                    active == 0 && !sticky,
                    "returning to the first turn left active={active} sticky={sticky}"
                );
                if !self.first_turn_geometry_ready(
                    "toc_return_first_geometry_wait",
                    app,
                    window,
                    cx,
                )? {
                    return Ok(false);
                }
                Self::scroll_reading(app, window, cx, point(px(0.), px(-300.)))?;
                self.wait_until = Some(Instant::now());
                self.stage = 27;
            }
            27 => {
                if !self.wait_after_action(140, "toc_anchor_prepare_frame", app, window, cx)? {
                    return Ok(false);
                }
                let top = app.assistant.conversation_list.logical_scroll_top();
                ensure!(
                    top.item_ix == 0 && f32::from(top.offset_in_item) > 50.,
                    "scroll preparation for streaming anchor failed: {top:?}"
                );
                let reading = Self::reading_bounds(app, cx)?;
                let sticky = Self::check_pinned_sticky(app, cx, reading)?;
                self.saved_anchor = Some((top.item_ix, top.offset_in_item));
                self.saved_sticky = Some(sticky);
                app.chat
                    .output
                    .push_str("\n\nStreamed history anchor update while reading an earlier turn.");
                app.sync_assistant_history(cx);
                self.sample("conversation_stream_anchor", Edit::Frame, app, window, cx);
                self.stage = 28;
            }
            28 => {
                let top = app.assistant.conversation_list.logical_scroll_top();
                let (saved_ix, saved_offset) = self
                    .saved_anchor
                    .context("saved streaming anchor missing")?;
                ensure!(
                    top.item_ix == saved_ix
                        && (f32::from(top.offset_in_item) - f32::from(saved_offset)).abs() <= 1.,
                    "streaming update changed conversation anchor: before=({saved_ix}, {saved_offset:?}) after={top:?}"
                );
                let active = app
                    .assistant
                    .history_view
                    .as_ref()
                    .context("history view")?
                    .read(cx)
                    .toc_active_turn();
                ensure!(
                    active == saved_ix,
                    "streaming update changed TOC highlight from {saved_ix} to {active}"
                );
                let reading = Self::reading_bounds(app, cx)?;
                let sticky = Self::check_pinned_sticky(app, cx, reading)?;
                let saved = self.saved_sticky.context("saved sticky header missing")?;
                ensure!(
                    (f32::from(sticky.top()) - f32::from(saved.top())).abs() <= 1.
                        && (f32::from(sticky.left()) - f32::from(saved.left())).abs() <= 1.,
                    "streaming update moved sticky header: before={saved:?} after={sticky:?}"
                );
                let layout = Self::conversation_layout(app, window, cx)?;
                ensure!(
                    layout.cards >= 1,
                    "streaming update lost conversation cards"
                );
                self.note(
                    "streaming history update preserves conversation scroll anchor and sticky highlight",
                    json!({
                        "item_ix":top.item_ix,
                        "offset_before":f32::from(saved_offset),
                        "offset_after":f32::from(top.offset_in_item)
                    }),
                );
                self.original_viewport = window.viewport_size();
                window.resize(size(px(520.), px(860.)));
                self.wait_until = Some(Instant::now());
                self.stage = 29;
            }
            29 => {
                if !self.wait_after_action(350, "toc_rail_frame", app, window, cx)? {
                    return Ok(false);
                }
                let viewport = window.viewport_size();
                ensure!(
                    (f32::from(viewport.width) - 520.).abs() <= 2.,
                    "rail resize did not settle: viewport={viewport:?}"
                );
                let structure = Self::check_toc_structure(app, window, cx, 2, 4)?;
                let panel = structure.panel;
                let reading = structure.reading;
                ensure!(
                    panel.size.width < px(80.),
                    "rail TOC panel has unexpected width: {panel:?}"
                );
                let active = app
                    .assistant
                    .history_view
                    .as_ref()
                    .context("history view")?
                    .read(cx)
                    .toc_active_turn();
                ensure!(active == 0, "rail resize changed active turn to {active}");
                Self::check_pinned_sticky(app, cx, reading)?;
                self.note(
                    "narrow window switches conversation directory to rail with pinned sticky header",
                    json!({"mode":2,"panel_width":f32::from(panel.size.width)}),
                );
                self.click_toc_item(app, 3, window, cx)?;
                self.stage = 30;
            }
            30 => {
                if !self.wait_after_action(180, "toc_rail_click_frame", app, window, cx)? {
                    return Ok(false);
                }
                let top = app.assistant.conversation_list.logical_scroll_top();
                ensure!(
                    top.item_ix == 3 && f32::from(top.offset_in_item).abs() <= 0.5,
                    "rail TOC last item click did not jump to latest turn: {top:?}"
                );
                let active = app
                    .assistant
                    .history_view
                    .as_ref()
                    .context("history view")?
                    .read(cx)
                    .toc_active_turn();
                ensure!(
                    active == 3,
                    "rail TOC click did not update active turn: active={active}"
                );
                self.note(
                    "rail TOC item native click jumps to the latest turn",
                    json!({"mode":2,"item":3}),
                );
                window.resize(size(px(380.), px(860.)));
                self.wait_until = Some(Instant::now());
                self.stage = 31;
            }
            31 => {
                if !self.wait_after_action(350, "toc_popup_mode_frame", app, window, cx)? {
                    return Ok(false);
                }
                let viewport = window.viewport_size();
                ensure!(
                    (f32::from(viewport.width) - 380.).abs() <= 2.,
                    "popup resize did not settle: viewport={viewport:?}"
                );
                let (mode, panel, reading, popup_open, popup, controls) = {
                    let history = app
                        .assistant
                        .history_view
                        .as_ref()
                        .context("history view")?
                        .read(cx);
                    (
                        history.toc_mode(),
                        history.toc_panel_bounds(),
                        history.toc_reading_bounds(),
                        history.toc_popup_open(),
                        history.toc_popup_bounds(),
                        history.mode_bounds(),
                    )
                };
                ensure!(
                    mode == 3,
                    "narrow width did not select popup TOC mode: {mode}"
                );
                ensure!(
                    panel.is_none(),
                    "popup TOC mode still painted a side panel: {panel:?}"
                );
                ensure!(
                    !popup_open && popup.is_none(),
                    "popup opened without pointer input"
                );
                let reading = reading.context("popup TOC reading bounds missing")?;
                ensure!(
                    reading.left() >= px(-1.)
                        && reading.right() <= viewport.width + px(1.)
                        && reading.size.width > px(250.)
                        && reading.size.height > px(120.),
                    "popup TOC mode has invalid reading bounds: {reading:?}, viewport={viewport:?}"
                );
                let controls = controls.context("answer view controls not laid out")?;
                let at = point(reading.right() - px(46.), controls[0].center().y);
                ensure!(
                    at.x > px(0.)
                        && at.x < viewport.width
                        && at.y > px(0.)
                        && at.y < viewport.height,
                    "popup summary click point is outside viewport: {at:?}, viewport={viewport:?}"
                );
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(at),
                        native_probe_input::MouseEvent::Up(at),
                    ],
                )?;
                self.wait_until = Some(Instant::now());
                self.stage = 32;
            }
            32 => {
                if !self.wait_after_action(180, "toc_popup_open_frame", app, window, cx)? {
                    return Ok(false);
                }
                let (open, popup, items, reading, titles) = {
                    let history = app
                        .assistant
                        .history_view
                        .as_ref()
                        .context("history view")?
                        .read(cx);
                    (
                        history.toc_popup_open(),
                        history.toc_popup_bounds(),
                        history.toc_item_bounds(),
                        history.toc_reading_bounds(),
                        history.toc_titles(),
                    )
                };
                ensure!(open, "native summary click did not open popup directory");
                let popup = popup.context("popup directory bounds missing")?;
                let reading = reading.context("popup reading bounds missing")?;
                ensure!(
                    popup.size.width > px(200.)
                        && popup.size.height > px(80.)
                        && popup.left() >= reading.left() - px(1.)
                        && popup.right() <= reading.right() + px(1.)
                        && popup.top() >= reading.top() - px(1.)
                        && popup.bottom() <= reading.bottom() + px(1.),
                    "popup directory escapes reading bounds: popup={popup:?}, reading={reading:?}"
                );
                ensure!(
                    titles.len() == 4 && items.len() == 4,
                    "popup directory items mismatch: titles={} items={}",
                    titles.len(),
                    items.len()
                );
                for (index, item) in items.iter().enumerate() {
                    ensure!(
                        item.size.width > px(200.)
                            && item.size.width <= popup.size.width + px(1.)
                            && item.size.height > px(10.)
                            && item.left() >= popup.left() - px(1.)
                            && item.right() <= popup.right() + px(1.),
                        "popup item {index} has invalid width or horizontal bounds: item={item:?}, popup={popup:?}"
                    );
                    if let Some(next) = items.get(index + 1) {
                        ensure!(
                            item.bottom() <= next.top() + px(1.),
                            "popup items {index} and {} are out of order or overlap: {item:?}, {next:?}",
                            index + 1
                        );
                    }
                }
                self.note(
                    "popup directory opens from narrow summary within reading bounds",
                    json!({
                        "mode":3,
                        "popup_width":f32::from(popup.size.width),
                        "popup_height":f32::from(popup.size.height),
                        "reading_height":f32::from(reading.size.height)
                    }),
                );
                Self::scroll_popup_to_top(app, window, cx)?;
                self.wait_until = Some(Instant::now());
                self.stage = 35;
            }
            35 => {
                if !self.wait_after_action(160, "toc_popup_scroll_top_frame", app, window, cx)? {
                    return Ok(false);
                }
                let (open, popup, items) = {
                    let history = app
                        .assistant
                        .history_view
                        .as_ref()
                        .context("history view")?
                        .read(cx);
                    (
                        history.toc_popup_open(),
                        history.toc_popup_bounds(),
                        history.toc_item_bounds(),
                    )
                };
                ensure!(open, "popup directory closed while scrolling to top");
                let popup = popup.context("popup directory bounds missing after scroll")?;
                let item = items
                    .first()
                    .copied()
                    .context("first popup item bounds missing after scroll")?;
                let left = f32::from(item.left()).max(f32::from(popup.left()));
                let right = f32::from(item.right()).min(f32::from(popup.right()));
                let top = f32::from(item.top()).max(f32::from(popup.top()));
                let bottom = f32::from(item.bottom()).min(f32::from(popup.bottom()));
                ensure!(
                    right - left > 4. && bottom - top > 4.,
                    "first popup item has no clickable intersection after scrolling to top: item={item:?}, popup={popup:?}"
                );
                let viewport = window.viewport_size();
                let at = point(px((left + right) / 2.), px((top + bottom) / 2.));
                ensure!(
                    at.x >= px(0.)
                        && at.x <= viewport.width
                        && at.y >= px(0.)
                        && at.y <= viewport.height,
                    "first popup item intersection is outside viewport: {at:?}, viewport={viewport:?}"
                );
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(at),
                        native_probe_input::MouseEvent::Up(at),
                    ],
                )?;
                self.wait_until = Some(Instant::now());
                self.stage = 33;
            }
            33 => {
                if !self.wait_after_action(180, "toc_popup_close_frame", app, window, cx)? {
                    return Ok(false);
                }
                let (open, popup, active) = {
                    let history = app
                        .assistant
                        .history_view
                        .as_ref()
                        .context("history view")?
                        .read(cx);
                    (
                        history.toc_popup_open(),
                        history.toc_popup_bounds(),
                        history.toc_active_turn(),
                    )
                };
                ensure!(
                    !open && popup.is_none(),
                    "popup item click did not close popup: open={open} bounds={popup:?}"
                );
                let top = app.assistant.conversation_list.logical_scroll_top();
                ensure!(
                    top.item_ix == 0 && f32::from(top.offset_in_item).abs() <= 0.5 && active == 0,
                    "popup item click did not return to first turn: top={top:?} active={active}"
                );
                self.note(
                    "popup directory item click closes popup and returns to first turn",
                    json!({"item":0}),
                );
                window.resize(self.original_viewport);
                self.wait_until = Some(Instant::now());
                self.stage = 34;
            }
            34 => {
                if !self.wait_after_action(350, "toc_wide_return_frame", app, window, cx)? {
                    return Ok(false);
                }
                let viewport = window.viewport_size();
                ensure!(
                    (f32::from(viewport.width) - f32::from(self.original_viewport.width)).abs()
                        <= 2.,
                    "wide resize did not restore original viewport: {viewport:?}"
                );
                let structure = Self::check_toc_structure(app, window, cx, 1, 4)?;
                let panel = structure.panel;
                ensure!(
                    panel.size.width > px(120.) && panel.size.width < px(240.),
                    "restored wide TOC panel has unexpected width: {panel:?}"
                );
                let active = app
                    .assistant
                    .history_view
                    .as_ref()
                    .context("history view")?
                    .read(cx)
                    .toc_active_turn();
                ensure!(active == 0, "wide return changed active turn to {active}");
                self.note(
                    "TOC responsive modes return from popup to wide geometry without losing turns",
                    json!({
                        "mode":1,
                        "turns":4,
                        "viewport_width":f32::from(viewport.width)
                    }),
                );
                self.report(true, None)?;
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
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
        self.report(false, Some(error))
    }
    fn cleanup(&mut self, _app: &mut AppView, _window: &mut Window, cx: &mut Context<AppView>) {
        self.clipboard_restore(cx);
    }
}
