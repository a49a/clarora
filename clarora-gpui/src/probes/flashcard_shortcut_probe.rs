//! Native flashcard shortcut acceptance; isolated SQLite, no external AI service.
// Failure scenarios specified before production changes:
// - Space does not play/pause/replay an audio card, or flips it by mistake.
// - A text-only card does not degrade Space to flip.
// - Clicking selectable card text changes focus or double-flips the card.
// - Enter does not flip, or flips the back while blind listening is masking it.
// - Space/Enter/IME typing in the assistant, modified keys, held-repeat or a
//   dialog acts on the background card.
// - Explicit review controls retain stale editor focus; Discover differs.
// Replay failure scenarios specified before adding replay acceptance:
// - Space pauses instead of replaying an ended clip, replays a stale shared
//   file, starts at zero, overruns the clip end or changes the card.
// - R fails to replay the paused clip from its saved start/range or flips the card.
// - A card without media restarts the old player; fixture survives restoration.
// Blind-then-reveal failure scenarios specified before adding the mode:
// - Enter while blind flips the back instead of only lifting the mask.
// - Persisted mode strings or pass transitions disagree with the pure helpers.
// - Speed stepping escapes 0.50×–2.00× or keeps floating-point tails.
// Notes failure scenarios specified before adding notes acceptance:
// - An unrevealed card shows or opens notes before flipping.
// - Space/Enter/digits/arrows typed into the note input flip, replay or grade.
// - Collapsing the note panel leaves keyboard focus in a removed input.
// - Opening the panel changes the selected card or resets its revealed face.
use crate::*;
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

static NOTE_BOUNDS: OnceLock<Mutex<BTreeMap<&'static str, Bounds<Pixels>>>> = OnceLock::new();
fn note_bounds_map() -> &'static Mutex<BTreeMap<&'static str, Bounds<Pixels>>> {
    NOTE_BOUNDS.get_or_init(Default::default)
}
pub(crate) fn note_probe_active() -> bool {
    std::env::args()
        .any(|arg| arg == "--ui-controller-check" || arg == "--ui-controller-quit-check")
}
pub(crate) fn record_note_probe(name: &'static str, bounds: Bounds<Pixels>) {
    if note_probe_active() {
        note_bounds_map().lock().unwrap().insert(name, bounds);
    }
}
pub(crate) fn reset_note_probe() {
    note_bounds_map().lock().unwrap().clear();
}
pub(crate) fn note_probe_bounds(name: &'static str) -> Option<Bounds<Pixels>> {
    note_bounds_map().lock().unwrap().get(name).copied()
}
fn note_bounds(name: &'static str) -> Result<[f32; 4]> {
    let bounds = note_probe_bounds(name).with_context(|| format!("missing {name} bounds"))?;
    Ok([
        f32::from(bounds.left()),
        f32::from(bounds.top()),
        f32::from(bounds.right()),
        f32::from(bounds.bottom()),
    ])
}
fn click_center(
    window: &Window,
    cx: &mut Context<AppView>,
    bounds: [f32; 4],
    label: &str,
) -> Result<()> {
    let at = point(
        px((bounds[0] + bounds[2]) / 2.),
        px((bounds[1] + bounds[3]) / 2.),
    );
    ensure!(
        f32::from(at.x) >= 0.
            && f32::from(at.x) <= f32::from(window.viewport_size().width)
            && f32::from(at.y) >= 0.
            && f32::from(at.y) <= f32::from(window.viewport_size().height),
        "{label} is outside the viewport: bounds={bounds:?}, at={at:?}"
    );
    native_probe_input::send(
        window,
        cx,
        vec![
            native_probe_input::MouseEvent::Down(at),
            native_probe_input::MouseEvent::Up(at),
        ],
    )
}
fn click_selection_offer(
    app: &AppView,
    index: usize,
    count: usize,
    window: &Window,
    cx: &mut Context<AppView>,
) -> Result<()> {
    let (_, position) = app
        .assistant
        .offer
        .as_ref()
        .context("flashcard selection has no floating action bar")?;
    let viewport = window.viewport_size();
    let width = crate::assistant_ui::selection_offer_width(count)
        .min(f32::from(viewport.width) - 16.)
        .max(200.);
    let left = position.x.min(viewport.width - px(width + 8.)).max(px(8.));
    let top = (position.y + px(12.))
        .min(viewport.height - px(52.))
        .max(px(8.));
    let inner = width - 8.;
    let button_width = (inner - (count as f32 - 1.) * 4.) / count as f32;
    let point = point(
        left + px(4. + index as f32 * (button_width + 4.) + button_width / 2.),
        top + px(22.),
    );
    ensure!(
        f32::from(point.x) >= 0.
            && f32::from(point.x) <= f32::from(viewport.width)
            && f32::from(point.y) >= 0.
            && f32::from(point.y) <= f32::from(viewport.height),
        "floating action button is outside viewport: point={point:?}, viewport={viewport:?}"
    );
    Flow::draw(window, cx);
    native_probe_input::send(
        window,
        cx,
        vec![
            native_probe_input::MouseEvent::Down(point),
            native_probe_input::MouseEvent::Up(point),
        ],
    )
}

static FRONT: OnceLock<Mutex<Option<Bounds<Pixels>>>> = OnceLock::new();
pub(crate) fn front_probe() -> Option<AnyElement> {
    if !std::env::args()
        .any(|arg| arg == "--ui-controller-check" || arg == "--ui-controller-quit-check")
    {
        return None;
    }
    Some(
        canvas(
            |_, _, _| (),
            |bounds, _, _, _| {
                *FRONT.get_or_init(Default::default).lock().unwrap() = Some(bounds);
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element(),
    )
}

pub(crate) struct Flow {
    out: PathBuf,
    started: Instant,
    stage_started: Instant,
    stage: u8,
    cases: Vec<Value>,
    question: String,
    assistant_open: bool,
    assistant_enabled: bool,
    assistant_legacy: bool,
    due: bool,
    filter: String,
    pointer_diagnostics: Vec<Value>,
    replay_path: PathBuf,
    replay_card: String,
    replay_index: usize,
    replay_revealed: bool,
    replay_revision: u64,
    late_pause_retry: Option<u64>,
    paused_position: f64,
    replay_resumed_noted: bool,
    paused_replay_started: Option<Instant>,
    original_rate: f64,
    original_repeat: PlaybackMode,
    original_play_mode: clarora_gpui::flashcard_play_mode::FlashcardPlayMode,
    note_cards: usize,
    notes_guard_checked: bool,
    word_click_path: PathBuf,
    word_click_card: String,
    word_click_expected: f64,
    word_click_second_expected: f64,
    word_click_revision: u64,
    word_loop_request: u64,
    discover_card: String,
}
impl Flow {
    pub(crate) fn new(out: &Path) -> Self {
        Self {
            out: out.into(),
            started: Instant::now(),
            stage_started: Instant::now(),
            stage: 0,
            cases: vec![],
            question: String::new(),
            assistant_open: false,
            assistant_enabled: false,
            assistant_legacy: false,
            due: false,
            filter: String::new(),
            pointer_diagnostics: vec![],
            replay_path: PathBuf::new(),
            replay_card: String::new(),
            replay_index: 0,
            replay_revealed: false,
            replay_revision: 0,
            late_pause_retry: None,
            paused_position: 0.,
            replay_resumed_noted: false,
            paused_replay_started: None,
            original_rate: 1.,
            original_repeat: PlaybackMode::Normal,
            original_play_mode: Default::default(),
            note_cards: 0,
            notes_guard_checked: false,
            word_click_path: PathBuf::new(),
            word_click_card: String::new(),
            word_click_expected: 0.,
            word_click_second_expected: 0.,
            word_click_revision: 0,
            word_loop_request: 0,
            discover_card: String::new(),
        }
    }
    pub(crate) fn cases(&self) -> Vec<Value> {
        self.cases.clone()
    }
    fn advance(&mut self) {
        self.stage += 1;
        self.stage_started = Instant::now();
        let _ = fs::write(self.out.join("flashcard-shortcut-progress.json"), serde_json::to_vec_pretty(&json!({"stage":self.stage,"cases":self.cases,"pointer_diagnostics":self.pointer_diagnostics,"elapsed_ms":self.started.elapsed().as_millis()})).unwrap());
    }
    fn settled(&self) -> bool {
        self.stage_started.elapsed() >= Duration::from_millis(120)
    }
    fn note(&mut self, case: &str) {
        self.cases.push(json!({"case":case,"passed":true}));
    }
    fn playback_contract(&mut self) -> Result<()> {
        use clarora_gpui::flashcard_play_mode::{
            FlashcardPhase, FlashcardPlayMode, FlashcardProgress,
        };
        for value in ["once", "loop"] {
            ensure!(
                FlashcardPlayMode::parse(value).serialize() == value,
                "play mode roundtrip failed for {value}"
            );
        }
        for value in ["blind:2:2", "blind:3:3", "blind:2:1"] {
            ensure!(
                FlashcardPlayMode::parse(value).serialize() == value,
                "blind mode roundtrip failed for {value}"
            );
        }
        ensure!(
            FlashcardPlayMode::parse("blind:0:2") == FlashcardPlayMode::Once
                && FlashcardPlayMode::parse("nonsense") == FlashcardPlayMode::Once
                && FlashcardPlayMode::parse("blind:2") == FlashcardPlayMode::Once,
            "invalid persisted play mode did not fall back to Once"
        );
        self.note("flashcard play mode persists once/loop/blind:N:M and rejects invalid values");

        let mode = FlashcardPlayMode::BlindThenReveal {
            blind: 2,
            reveal: 2,
        };
        let mut progress = FlashcardProgress::start();
        ensure!(
            progress.blind_active(mode, true)
                && progress.phase(mode, true)
                    == Some(FlashcardPhase::Blind {
                        current: 1,
                        total: 2
                    }),
            "first blind pass did not hide the front"
        );
        progress.sync_pass(mode, 2);
        ensure!(
            progress.blind_active(mode, true),
            "second blind pass stopped hiding the front"
        );
        progress.sync_pass(mode, 3);
        ensure!(
            !progress.blind_active(mode, true)
                && progress.phase(mode, true)
                    == Some(FlashcardPhase::Reveal {
                        current: 1,
                        total: 2
                    }),
            "first reveal pass did not lift the mask"
        );
        progress.sync_pass(mode, 4);
        ensure!(
            progress.phase(mode, true)
                == Some(FlashcardPhase::Reveal {
                    current: 2,
                    total: 2
                }),
            "final reveal pass badge was wrong"
        );
        progress.finish(mode);
        ensure!(
            progress.finished() && !progress.blind_active(mode, true),
            "finished blind mode returned to masking"
        );
        let mut early = FlashcardProgress::start();
        early.reveal_text();
        ensure!(
            early.manual_reveal() && !early.blind_active(mode, true),
            "manual early reveal did not lift the mask"
        );
        ensure!(
            !FlashcardProgress::start().blind_active(mode, false),
            "text-only card activated the blind mask"
        );
        self.note(
            "blind/reveal passes hide then auto-reveal the front; text-only cards never mask",
        );

        ensure!(
            clarora_gpui::media::normalize_rate(8.) == 2.
                && clarora_gpui::media::normalize_rate(0.1) == 0.5
                && clarora_gpui::media::normalize_rate(1.234) == 1.25
                && clarora_gpui::media::normalize_rate(f64::NAN) == 1.
                && clarora_gpui::media::step_rate(2., 1) == 2.
                && clarora_gpui::media::step_rate(0.5, -1) == 0.5
                && clarora_gpui::media::step_rate(1., 1) == 1.05,
            "speed stepping/clamping disagreed with 0.05× in 0.5..=2.0"
        );
        ensure!(
            clarora_gpui::media::rate_label(1.) == "1×"
                && clarora_gpui::media::rate_label(1.25) == "1.25×"
                && clarora_gpui::media::rate_label(1.5) == "1.5×"
                && clarora_gpui::media::rate_precise_label(1.) == "1.00×"
                && clarora_gpui::media::rate_preset_label(1.) == "1.0×"
                && clarora_gpui::media::rate_preset_label(1.5) == "1.5×"
                && clarora_gpui::media::rate_preset_label(0.75) == "0.75×",
            "speed labels retained trailing zeroes in the compact entry"
        );
        self.note("speed slider steps by 0.05×, clamps to 0.50×–2.00× and formats compact labels");
        Ok(())
    }
    fn replay_note(&mut self, case: &str, app: &AppView) {
        let state = app.media.player.snapshot();
        let end_gap = app
            .current_card()
            .map(|card| (card.end - state.position).max(0.));
        self.cases.push(json!({"case":case,"passed":true,"card":app.current_card(),"index":app.index,"revealed":app.revealed,
            "player":{"path":state.path,"position":state.position,"duration":state.duration,"paused":state.paused,"eof":state.eof,"load_revision":state.load_revision},
            "paused_replay_elapsed_ms":self.paused_replay_started.map(|at|at.elapsed().as_millis()),
            "null_audio_eof_time_pos_may_lag":state.eof,"reported_end_gap_seconds":if state.eof {end_gap} else {None}}));
    }
    fn same_replay_card(&self, app: &AppView) -> Result<()> {
        ensure!(
            app.current_card()
                .is_some_and(|card| card.id == self.replay_card)
                && app.index == self.replay_index
                && app.revealed == self.replay_revealed,
            "the shortcut changed the selected card or revealed face"
        );
        Ok(())
    }
    fn at_replay_start(&self, app: &AppView) -> bool {
        let state = app.media.player.snapshot();
        state.path == self.replay_path.to_string_lossy()
            && state.load_revision > self.replay_revision
            && !state.paused
            && !state.eof
            && (0.95..=1.6).contains(&state.position)
    }
    fn restore(
        &self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        app.media.player.set("pause", "yes");
        app.lib.delete("clip_cards", "native-replay-shortcut")?;
        app.media.rate = self.original_rate;
        app.media.session.mode = self.original_repeat;
        app.card_play_mode = self.original_play_mode;
        app.lib
            .set_setting("flashcard_play_mode", &self.original_play_mode.serialize())?;
        app.handle(Action::Page("flashcard".into()), window, cx);
        app.handle(Action::ReviewMode(self.due), window, cx);
        app.handle(Action::Filter(self.filter.clone()), window, cx);
        self.restore_assistant(app, window, cx);
        Ok(())
    }

    fn restore_assistant(&self, app: &mut AppView, window: &mut Window, cx: &mut Context<AppView>) {
        app.set(crate::InputKey::Question, self.question.clone(), window, cx);
        if app.assistant_open != self.assistant_open {
            app.handle(Action::Assistant, window, cx);
        }
        let context_changed = app.assistant.enabled != self.assistant_enabled
            || app.assistant.legacy != self.assistant_legacy;
        app.assistant.enabled = self.assistant_enabled;
        app.assistant.legacy = self.assistant_legacy;
        if context_changed {
            app.chat_requested_context.clear();
            app.sync_chat(window, cx);
        }
        window.focus(&app.focus, cx);
    }
    fn report(&self, passed: bool, error: Option<String>) -> Result<()> {
        fs::write(
            self.out.join("flashcard-shortcut-report.json"),
            serde_json::to_vec_pretty(&json!({
                "passed":passed,"error":error,"stage":self.stage,"cases":self.cases,
                "native_pointer_and_dispatched_keystrokes":true,"hidden_window":true,
                "physical_keyboard_verified":false,"external_ai_used":false,"independent_review":false,
                "pointer_diagnostics":self.pointer_diagnostics,"paused_position":self.paused_position
            }))?,
        )?;
        Ok(())
    }
    fn draw(window: &Window, cx: &mut Context<AppView>) {
        let handle = window.window_handle();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                window.draw(cx).clear(cx);
            });
        });
    }
    fn keys(window: &Window, cx: &mut Context<AppView>, keys: &[&str]) {
        let handle = window.window_handle();
        let os = cx.platform_info().os;
        let keys = keys
            .iter()
            .map(|k| Keystroke::parse_with_os(k, os).expect("flashcard diagnostic key"))
            .collect::<Vec<_>>();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                window.draw(cx).clear(cx);
                for key in keys {
                    window.dispatch_keystroke(key, cx);
                }
                window.draw(cx).clear(cx);
            });
        });
    }
    pub(crate) fn step(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        let result = self.inner(app, window, cx);
        if let Err(error) = &result {
            let _ = self.report(false, Some(format!("{error:#}")));
        }
        result
    }
    fn inner(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        let observed = app.media.player.snapshot();
        ensure!(
            self.started.elapsed() < Duration::from_secs(60),
            "flashcard key timeout stage {}, position={}, paused={}, eof={}, revision={}, path={}",
            self.stage,
            observed.position,
            observed.paused,
            observed.eof,
            observed.load_revision,
            observed.path
        );
        match self.stage {
            0 => {
                app.media.player = Player::without_audio_device();
                app.media.preloader = Player::without_audio_device();
                self.question = app.value(crate::InputKey::Question, cx);
                self.assistant_open = app.assistant_open;
                self.assistant_enabled = app.assistant.enabled;
                self.assistant_legacy = app.assistant.legacy;
                self.due = app.due;
                self.filter = app.card_filter.clone();
                self.original_rate = app.media.rate;
                self.original_repeat = app.media.session.mode;
                self.original_play_mode = app.card_play_mode;
                self.playback_contract()?;
                app.handle(Action::Page("flashcard".into()), window, cx);
                app.handle(Action::ReviewMode(false), window, cx);
                app.handle(Action::Filter("sentence".into()), window, cx);
                Self::draw(window, cx);
            }
            1 => {
                if !app.cards_ready() || app.current_card().is_none() {
                    return Ok(false);
                }
                ensure!(!app.revealed, "initial flashcard already revealed");
                Self::keys(window, cx, &["space"]);
            }
            2 => {
                if !self.settled() {
                    return Ok(false);
                }
                ensure!(app.revealed, "page Space did not reveal answer");
                self.note("Space reveals answer directly from flashcard page");
                Self::keys(window, cx, &["space"]);
            }
            3 => {
                if !self.settled() {
                    return Ok(false);
                }
                ensure!(
                    !app.revealed,
                    "second Space did not hide answer or flipped twice"
                );
                self.note("second Space hides answer with exactly one flip per key");
                let bounds = (*FRONT.get_or_init(Default::default).lock().unwrap())
                    .context("card front probe was not painted")?;
                ensure!(
                    bounds.size.width > px(80.) && bounds.size.height > px(20.),
                    "invalid painted front bounds"
                );
                let position = point(bounds.left() + px(10.), bounds.top() + px(25.));
                self.pointer_diagnostics.push(json!({"phase":"before native front click",
                    "bounds":{"left":f32::from(bounds.left()),"top":f32::from(bounds.top()),"width":f32::from(bounds.size.width),"height":f32::from(bounds.size.height)},
                    "point":[f32::from(position.x),f32::from(position.y)],
                    "viewport":[f32::from(window.viewport_size().width),f32::from(window.viewport_size().height)],
                    "page_scroll":[f32::from(app.page_scroll.offset().x),f32::from(app.page_scroll.offset().y)],
                    "assistant_open":app.assistant_open,
                    "context":format!("{:?}",window.context_stack())}));
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(position),
                        native_probe_input::MouseEvent::Up(position),
                    ],
                )?;
            }
            4 => {
                if self.stage_started.elapsed() < Duration::from_millis(350) {
                    return Ok(false);
                }
                self.pointer_diagnostics
                    .push(json!({"phase":"after native front click",
                    "focus_is_app":window.focused(cx)==Some(app.focus.clone()),
                    "context":format!("{:?}",window.context_stack()),
                    "revealed":app.revealed}));
                ensure!(
                    window.focused(cx) == Some(app.focus.clone())
                        || window
                            .context_stack()
                            .iter()
                            .any(|c| c.contains("TextView") || c.contains("SubtitleText")),
                    "native card-body click did not keep keyboard focus usable"
                );
                ensure!(
                    app.revealed,
                    "native click on the card body did not flip it"
                );
                self.note("native click on the card body flips the answer");
                Self::keys(window, cx, &["space"]);
            }
            5 => {
                if !self.settled() {
                    return Ok(false);
                }
                ensure!(
                    !app.revealed,
                    "Space ignored after native click on selectable card text"
                );
                self.note("Space still flips after native pointer focuses selectable card front");
                Self::keys(
                    window,
                    cx,
                    &["shift-space", "alt-space", "ctrl-space", "cmd-space"],
                );
            }
            6 => {
                if !self.settled() {
                    return Ok(false);
                }
                ensure!(!app.revealed, "modified Space flipped a card");
                let held = KeyDownEvent {
                    keystroke: Keystroke::parse("space").expect("probe held Space"),
                    is_held: true,
                    prefer_character_input: false,
                };
                let _ = app.handle_card_study_key(&held, window, cx);
                ensure!(!app.revealed, "held Space repeatedly flipped a card");
                self.note("modified Space and held repeat do not flip cards");
                if !app.assistant_open {
                    app.handle(Action::Assistant, window, cx);
                }
                app.set(crate::InputKey::Question, "", window, cx);
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |input, cx| input.focus(window, cx));
                Self::draw(window, cx);
            }
            7 => Self::keys(window, cx, &["space"]),
            8 => {
                if !self.settled() {
                    return Ok(false);
                }
                ensure!(
                    app.value(crate::InputKey::Question, cx) == " "
                        && !app.revealed
                        && app
                            .inputs
                            .textarea(crate::InputKey::Question)
                            .read(cx)
                            .focus_handle(cx)
                            .is_focused(window),
                    "assistant Space did not type normally or flipped background card"
                );
                self.note("Space types in assistant question without flipping background card");
                app.handle(Action::ReviewMode(false), window, cx);
                ensure!(
                    window.focused(cx) == Some(app.focus.clone()) && !app.revealed,
                    "review mode action retained stale input focus"
                );
            }
            9 => {
                if !app.cards_ready() || app.current_card().is_none() {
                    return Ok(false);
                }
                Self::keys(window, cx, &["space"]);
            }
            10 => {
                if !self.settled() {
                    return Ok(false);
                }
                ensure!(app.revealed, "Space failed after review mode control");
                self.note("review-mode selection returns keyboard to the flashcard");
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |input, cx| input.focus(window, cx));
                app.handle(Action::Flip, window, cx);
                ensure!(
                    !app.revealed && window.focused(cx) == Some(app.focus.clone()),
                    "flip control retained stale input focus"
                );
                Self::keys(window, cx, &["space"]);
            }
            11 => {
                if !self.settled() {
                    return Ok(false);
                }
                ensure!(app.revealed, "Space failed after explicit flip control");
                self.note("explicit flip control returns keyboard to the flashcard");
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |input, cx| input.focus(window, cx));
                app.handle(Action::Filter("sentence".into()), window, cx);
                ensure!(
                    window.focused(cx) == Some(app.focus.clone()),
                    "filter control retained stale input focus"
                );
                self.note("card filter selection returns keyboard to the flashcard");
                app.handle(Action::Page("discover".into()), window, cx);
            }
            12 => {
                if !app.cards_ready() || app.current_card().is_none() {
                    return Ok(false);
                }
                ensure!(!app.revealed, "discover opened revealed");
                // Discover mixes cards. Select a text-only fixture so Space is
                // deterministic; audio-card Space is covered by the clip stages.
                if let Some(index) = app.cards.iter().position(|card| card.media.is_empty()) {
                    app.index = index;
                    app.play_card();
                    window.focus(&app.focus, cx);
                }
                Self::keys(window, cx, &["space"]);
            }
            13 => {
                if !self.settled() {
                    return Ok(false);
                }
                let card = app.current_card().context("Discover lost its card")?;
                if card.media.is_empty() {
                    ensure!(app.revealed, "Discover Space did not flip a text-only card");
                    self.note("Discover shares the text-only Space flip fallback");
                } else {
                    let active = matches!(
                        app.media.session.owner(),
                        Some(PlaybackOwner::Card { kind, id })
                            if *kind == card.kind && *id == card.id
                    ) && app.media.session.path.as_deref()
                        == Some(Path::new(&card.media));
                    ensure!(
                        active && !app.revealed,
                        "Discover Space did not route to the card player"
                    );
                    self.replay_note("Discover Space plays an audio card without flipping", app);
                }
                self.replay_path = app.lib.root.join("media/replay-shortcut.wav");
                let mut writer = hound::WavWriter::create(
                    &self.replay_path,
                    hound::WavSpec {
                        channels: 1,
                        sample_rate: 16000,
                        bits_per_sample: 16,
                        sample_format: hound::SampleFormat::Int,
                    },
                )?;
                for _ in 0..64000 {
                    writer.write_sample(0i16)?;
                }
                writer.finalize()?;
                app.lib.put("clip_cards", json!({"id":"native-replay-shortcut","en_text":"Space controls only this saved clip.","zh_text":"空格只控制当前保存的片段。","audio_uri":self.replay_path,"start_ms":1000,"end_ms":2200}))?;
                app.handle(Action::Page("flashcard".into()), window, cx);
                app.handle(Action::ReviewMode(false), window, cx);
                app.handle(Action::Filter("clip".into()), window, cx);
            }
            14 => {
                if !app.cards_ready() || app.current_card().is_none() {
                    return Ok(false);
                }
                app.index = app
                    .cards
                    .iter()
                    .position(|card| card.id == "native-replay-shortcut")
                    .context("temporary replay clip missing from SQLite snapshot")?;
                app.revealed = false;
                self.replay_card = app.current_card().unwrap().id;
                self.replay_index = app.index;
                self.replay_revealed = app.revealed;
                app.media.rate = 1.;
                app.media.session.mode = PlaybackMode::Normal;
                app.media.preloaded_index = None;
                app.play_card();
                window.focus(&app.focus, cx);
            }
            15 => {
                let state = app.media.player.snapshot();
                if state.path != self.replay_path.to_string_lossy()
                    || self.late_pause_retry == Some(state.load_revision)
                    || state.position < 1.3
                {
                    return Ok(false);
                }
                // Space replays near EOF. If a delayed frame missed the pause
                // window, re-arm the fixture once and wait for a fresh load.
                if state.position >= 1.9 || state.eof {
                    ensure!(
                        self.late_pause_retry.is_none(),
                        "missed pause window twice at {}",
                        state.position
                    );
                    self.late_pause_retry = Some(state.load_revision);
                    app.play_card_manual();
                    return Ok(false);
                }
                if state.paused {
                    return Ok(false);
                }
                ensure!(
                    state.duration > 3.9,
                    "playback fixture has invalid duration"
                );
                self.replay_revision = state.load_revision;
                Self::keys(window, cx, &["space"]);
            }
            16 => {
                if !self.settled() {
                    return Ok(false);
                }
                let state = app.media.player.snapshot();
                if !state.paused
                    && state.load_revision == self.replay_revision
                    && self.stage_started.elapsed() < Duration::from_secs(2)
                {
                    return Ok(false);
                }
                ensure!(
                    state.path == self.replay_path.to_string_lossy()
                        && state.paused
                        && !state.eof
                        && state.position < 2.05
                        && state.load_revision == self.replay_revision,
                    "Space did not pause the active card clip at {} (load {} vs {})",
                    state.position,
                    state.load_revision,
                    self.replay_revision
                );
                self.same_replay_card(app)?;
                self.replay_note(
                    "Space pauses the active card clip without changing card or face",
                    app,
                );
                self.paused_position = state.position;
                self.replay_revision = state.load_revision;
                Self::keys(window, cx, &["r"]);
            }
            17 => {
                if !self.at_replay_start(app) {
                    return Ok(false);
                }
                let state = app.media.player.snapshot();
                let card = app.current_card().context("R replay lost the clip card")?;
                ensure!(
                    state.path == self.replay_path.to_string_lossy()
                        && state.duration > 3.9
                        && state.position >= card.start - 0.05
                        && state.position < card.end
                        && state.error.is_empty()
                        && (card.start - 1.).abs() < 0.0001
                        && (card.end - 2.2).abs() < 0.0001,
                    "R replay did not start inside the saved clip: position={}, duration={}, card={}..{}, error={:?}",
                    state.position,
                    state.duration,
                    card.start,
                    card.end,
                    state.error
                );
                self.same_replay_card(app)?;
                self.replay_revision = state.load_revision;
                self.replay_note(
                    "R replays the paused card clip from its saved start within the clip without changing card or face",
                    app,
                );
                Self::keys(window, cx, &["space"]);
            }
            18 => {
                if !self.settled() {
                    return Ok(false);
                }
                let state = app.media.player.snapshot();
                ensure!(
                    state.path == self.replay_path.to_string_lossy()
                        && state.paused
                        && state.load_revision == self.replay_revision
                        && (1.0..=2.2).contains(&state.position),
                    "Space did not pause the R-replayed card clip: paused={}, revision={}, expected_revision={}, position={}",
                    state.paused,
                    state.load_revision,
                    self.replay_revision,
                    state.position
                );
                self.same_replay_card(app)?;
                self.paused_position = state.position;
                self.replay_note(
                    "Space pauses the R-replayed card clip without changing card or face",
                    app,
                );
                Self::keys(window, cx, &["space"]);
            }
            19 => {
                let state = app.media.player.snapshot();
                if !self.replay_resumed_noted {
                    ensure!(
                        state.path == self.replay_path.to_string_lossy()
                            && state.load_revision == self.replay_revision,
                        "Space resume used a stale player path or revision: path={}, revision={}, expected_revision={}",
                        state.path,
                        state.load_revision,
                        self.replay_revision
                    );
                    ensure!(
                        !state.eof,
                        "played clip reached EOF before Space resume advance was observed: position={}, paused_position={}",
                        state.position,
                        self.paused_position
                    );
                    // mpv can briefly publish a slightly earlier timestamp after
                    // unpausing; keep polling until the first genuine advance.
                    if state.paused || state.position <= self.paused_position {
                        return Ok(false);
                    }
                    self.same_replay_card(app)?;
                    self.replay_note("Space resumes the paused card clip", app);
                    self.replay_resumed_noted = true;
                    app.handle(Action::Rate(2.), window, cx);
                    return Ok(false);
                }
                if !state.eof {
                    return Ok(false);
                }
                ensure!(
                    self.replay_resumed_noted
                        && state.path == self.replay_path.to_string_lossy()
                        && state.load_revision == self.replay_revision
                        && (1.0..=2.35).contains(&state.position)
                        && state.duration > 3.9
                        && state.error.is_empty()
                        && app
                            .current_card()
                            .is_some_and(|card| (card.start - 1.).abs() < 0.0001
                                && (card.end - 2.2).abs() < 0.0001),
                    "played clip overran saved end, changed player identity or used whole file: position={},duration={},path={},revision={},expected_revision={}",
                    state.position,
                    state.duration,
                    state.path,
                    state.load_revision,
                    self.replay_revision
                );
                self.same_replay_card(app)?;
                self.replay_note(
                    "played clip reaches EOF within its saved range before whole-file EOF",
                    app,
                );
                self.replay_revision = state.load_revision;
                Self::keys(window, cx, &["space"]);
            }
            20 => {
                if !self.at_replay_start(app) {
                    return Ok(false);
                }
                self.same_replay_card(app)?;
                self.replay_note("Space replays an ended clip from its saved start", app);
                app.handle(
                    Action::CardPlayMode(
                        clarora_gpui::flashcard_play_mode::FlashcardPlayMode::BlindThenReveal {
                            blind: 2,
                            reveal: 2,
                        },
                    ),
                    window,
                    cx,
                );
            }
            21 => {
                if !self.settled() {
                    return Ok(false);
                }
                let card = app.current_card().context("blind fixture lost the card")?;
                ensure!(
                    app.card_play_mode
                        == clarora_gpui::flashcard_play_mode::FlashcardPlayMode::BlindThenReveal {
                            blind: 2,
                            reveal: 2
                        }
                        && app
                            .card_playback
                            .progress_for(&clarora_gpui::flashcard_play_mode::target_key(
                                &card.kind, &card.id
                            ))
                            .pass()
                            == 1
                        && app.card_blind_active_for(&card),
                    "blind mode did not start on pass 1 with the text masked"
                );
                self.note("BlindThenReveal starts masked on the first pass");
                Self::keys(window, cx, &["enter"]);
            }
            22 => {
                if !self.settled() {
                    return Ok(false);
                }
                let card = app.current_card().context("blind fixture lost the card")?;
                let target = clarora_gpui::flashcard_play_mode::target_key(&card.kind, &card.id);
                ensure!(
                    app.card_playback.progress_for(&target).manual_reveal()
                        && !app.card_blind_active_for(&card)
                        && !app.revealed,
                    "Enter during blind listening flipped the back or left the text hidden"
                );
                self.note("Enter lifts the blind mask without revealing the back");
                self.restore(app, window, cx)?;
            }
            23 => {
                if !app.cards_ready() || app.current_card().is_none() {
                    return Ok(false);
                }
                let card = app.current_card().unwrap();
                ensure!(
                    card.media.is_empty() && !app.revealed,
                    "text-only fixture unexpectedly has media or opened revealed"
                );
                Self::keys(window, cx, &["enter"]);
            }
            24 => {
                if !self.settled() {
                    return Ok(false);
                }
                ensure!(app.revealed, "Enter did not flip a text-only flashcard");
                self.note("Enter flips a text-only flashcard");
                Self::keys(window, cx, &["enter"]);
            }
            25 => {
                if !self.settled() {
                    return Ok(false);
                }
                ensure!(!app.revealed, "second Enter did not hide the answer");
                self.note("Enter toggles the answer with exactly one flip per key");
                Self::keys(window, cx, &["space"]);
            }
            26 => {
                if !self.settled() {
                    return Ok(false);
                }
                ensure!(
                    app.revealed,
                    "Space did not degrade to flipping a text-only card"
                );
                self.note("Space degrades to flip when the card has no audio");
                Self::keys(window, cx, &["space"]);
            }
            27 => {
                if !app.cards_ready() || app.current_card().is_none() {
                    return Ok(false);
                }
                if !self.notes_guard_checked {
                    ensure!(!app.revealed, "restored fixture card remained flipped");
                    ensure!(
                        !app.lib
                            .list("clip_cards")?
                            .iter()
                            .any(|row| text(row, "id") == "native-replay-shortcut"),
                        "temporary replay clip was not removed"
                    );
                    ensure!(
                        app.assistant.enabled == self.assistant_enabled
                            && app.assistant.legacy == self.assistant_legacy,
                        "flashcard fixture changed the following controller's chat mode"
                    );
                    self.cases.push(json!({
                        "case":"flashcard fixture restores captured assistant mode before controller continues",
                        "passed":true,
                        "expected_enabled":self.assistant_enabled,
                        "expected_legacy":self.assistant_legacy,
                        "restored_enabled":app.assistant.enabled,
                        "restored_legacy":app.assistant.legacy,
                        "chat_context":app.chat.context,
                        "requested_context":app.chat.requested_context()
                    }));
                    // An unrevealed card must keep notes hidden and reject
                    // opening; Enter reveals before the panel can load.
                    let card = app.current_card().unwrap();
                    self.replay_card = card.id.clone();
                    self.replay_index = app.index;
                    self.replay_revealed = true;
                    self.note_cards = app.cards.len();
                    let state = app.media.player.snapshot();
                    self.replay_revision = state.load_revision;
                    self.paused_position = state.position;
                    app.handle(Action::CardNoteToggle, window, cx);
                    ensure!(
                        !app.card_notes.open
                            && app.card_notes.panel_bounds.borrow().is_none()
                            && app.status.contains("请先翻面再查看笔记"),
                        "unrevealed card opened notes or skipped the flip guard: open={}, panel={:?}, status={:?}",
                        app.card_notes.open,
                        app.card_notes.panel_bounds.borrow(),
                        app.status
                    );
                    self.note("unrevealed card keeps notes hidden and rejects opening");
                    Self::keys(window, cx, &["enter"]);
                    self.notes_guard_checked = true;
                    return Ok(false);
                }
                if !app.revealed {
                    return Ok(false);
                }
                // Card note input must own Space/Enter/digits/arrows while the
                // panel is open, then return those shortcuts after collapse.
                let card = app.current_card().context("note fixture lost card")?;
                ensure!(
                    card.id == self.replay_card && app.index == self.replay_index,
                    "Enter reveal before notes changed the selected card"
                );
                let target = clarora_gpui::annotations::card_target_id(&card.kind, &card.id);
                app.handle(Action::CardNoteToggle, window, cx);
                ensure!(
                    app.card_notes.open
                        && app.card_notes.loaded_target.as_deref() == Some(target.as_str()),
                    "note panel did not load the visible card"
                );
                ensure!(
                    app.current_card()
                        .is_some_and(|card| card.id == self.replay_card)
                        && app.index == self.replay_index
                        && app.revealed == self.replay_revealed,
                    "opening notes changed the selected card or face"
                );
                app.set(crate::InputKey::CardNote, "", window, cx);
                let focus = app
                    .inputs
                    .textarea(crate::InputKey::CardNote)
                    .read(cx)
                    .focus_handle(cx);
                window.focus(&focus, cx);
                Self::keys(
                    window,
                    cx,
                    &["space", "enter", "1", "2", "3", "left", "right"],
                );
            }
            28 => {
                if !self.settled() {
                    return Ok(false);
                }
                let typed = app.value(crate::InputKey::CardNote, cx);
                let state = app.media.player.snapshot();
                ensure!(
                    typed == " \n123"
                        && app
                            .current_card()
                            .is_some_and(|card| card.id == self.replay_card)
                        && app.index == self.replay_index
                        && app.revealed == self.replay_revealed
                        && app.cards.len() == self.note_cards
                        && state.load_revision == self.replay_revision
                        && (state.position - self.paused_position).abs() < 0.1,
                    "Space/Enter/digits/arrows in the note input flipped, graded or replayed: typed={typed:?}, revealed={}, index={}, cards={}, revision={}",
                    app.revealed,
                    app.index,
                    app.cards.len(),
                    state.load_revision
                );
                self.note("note input keeps Space, Enter, digits and arrows as text without flipping or grading");
                // The typed draft is not saved yet; only its input text changed.
                ensure!(
                    app.card_notes.note != " \n123",
                    "typing in the note input mutated the saved note"
                );
                Self::keys(window, cx, &["cmd-enter"]);
            }
            29 => {
                if !self.settled() {
                    return Ok(false);
                }
                let card = app.current_card().context("note save lost the card")?;
                let stored =
                    clarora_gpui::annotations::load_card_note(&app.lib, &card.kind, &card.id)?;
                ensure!(
                    app.card_notes.note == "123"
                        && stored == "123"
                        && app.assistant_open == self.assistant_open
                        && !app.chat.running
                        && app.assistant.error.is_empty(),
                    "Cmd+Enter in the note input did not save the trimmed note or triggered the assistant: cache={:?}, stored={:?}, assistant={}, running={}, error={:?}",
                    app.card_notes.note,
                    stored,
                    app.assistant_open,
                    app.chat.running,
                    app.assistant.error
                );
                ensure!(
                    window.focused(cx) == Some(app.focus.clone()),
                    "saving the note did not return focus to the flashcard"
                );
                self.note("Cmd+Enter saves the whole-card note and returns stimulus focus");
                // Emptying the input deletes the row instead of keeping a blank note.
                app.set(crate::InputKey::CardNote, "", window, cx);
                app.handle(Action::CardNoteSave, window, cx);
                ensure!(
                    clarora_gpui::annotations::load_card_note(&app.lib, &card.kind, &card.id)?
                        .is_empty()
                        && app.card_notes.note.is_empty(),
                    "saving an empty note did not delete the stored row"
                );
                self.note("saving an empty note removes the stored row");
                app.handle(Action::CardNoteToggle, window, cx);
                ensure!(
                    !app.card_notes.open && window.focused(cx) == Some(app.focus.clone()),
                    "collapsing notes did not return focus to the flashcard"
                );
                self.note("collapsing the note panel returns keyboard to the flashcard");
                Self::keys(window, cx, &["space"]);
            }
            30 => {
                if !self.settled() {
                    return Ok(false);
                }
                ensure!(
                    !app.revealed
                        && app
                            .current_card()
                            .is_some_and(|card| card.id == self.replay_card)
                        && app.index == self.replay_index,
                    "Space did not collapse the revealed card after the note panel closed"
                );
                self.note("Space collapses the revealed card after notes close");
                // Prepare a real audio clip card with source provenance so a
                // native click on a word can play from that subtitle position.
                let rows = app.lib.rows(
                    "SELECT id,audio_uri FROM listening_audios WHERE id='probe-audio-a'",
                    &[],
                )?;
                let row = rows
                    .first()
                    .context("audio card click fixture has no listening source")?;
                let audio_id = text(row, "id");
                let audio_path = text(row, "audio_uri");
                self.word_click_path = PathBuf::from(&audio_path);
                self.word_click_card = "native-card-word".into();
                app.lib.put(
                    "clip_cards",
                    json!({
                        "id": self.word_click_card.clone(),
                        "en_text": "A first sentence.",
                        "zh_text": "A 的第一句。",
                        "audio_uri": audio_path,
                        "start_ms": 0,
                        "end_ms": 3000
                    }),
                )?;
                let origin = clip_marks::Origin {
                    source: clip_marks::Source::audio(&audio_id),
                    start: 0.,
                    end: 3.,
                    instance_id: None,
                };
                app.lib.put(
                    "ai_records",
                    json!({
                        "id": format!("clip-origin:clip:{}", self.word_click_card),
                        "kind": "clip_origin",
                        "payload": serde_json::to_string(&origin)?,
                        "created_at": clarora_gpui::data::now()
                    }),
                )?;
                let card = Card {
                    kind: "clip".into(),
                    id: self.word_click_card.clone(),
                    front: "A first sentence.".into(),
                    back: "A 的第一句。".into(),
                    media: audio_path,
                    start: 0.,
                    end: 3.,
                };
                let spans = clip_marks::audio_card_word_spans(&app.lib, &card, 0.);
                ensure!(
                    spans.len() == 3,
                    "audio card click fixture did not resolve three word spans: {spans:?}"
                );
                self.word_click_expected = spans[1].start;
                ensure!(
                    (self.word_click_expected - 3. * 2. / 17.).abs() < 0.05
                        && spans[2].start > self.word_click_expected + 0.4,
                    "audio card click fixture word times were not mapped to the SRT cue: {spans:?}"
                );
                app.handle(Action::ReviewMode(false), window, cx);
                app.handle(Action::Filter("clip".into()), window, cx);
                Self::draw(window, cx);
            }
            31 => {
                if !app.cards_ready() {
                    return Ok(false);
                }
                let card = app
                    .current_card()
                    .context("audio card click fixture lost its queue")?;
                if card.id != self.word_click_card {
                    let Some(index) = app
                        .cards
                        .iter()
                        .position(|card| card.id == self.word_click_card)
                    else {
                        return Ok(false);
                    };
                    app.index = index;
                    app.revealed = false;
                    app.media.release();
                    app.card_playback.clear();
                    Self::draw(window, cx);
                    return Ok(false);
                }
                app.media.release();
                app.card_playback.clear();
                ensure!(
                    app.page == "flashcard"
                        && !app.revealed
                        && card.media == self.word_click_path.to_string_lossy(),
                    "audio card click fixture did not settle on its first face"
                );
                Self::draw(window, cx);
            }
            32 => {
                ensure!(
                    app.current_card()
                        .is_some_and(|card| card.id == self.word_click_card)
                        && !app.revealed,
                    "audio card click fixture was not visible before clicking"
                );
                let fragments = app
                    .subtitle_text
                    .borrow()
                    .probe_fragments(subtitle_text_ui::Surface::Card);
                let Some((_, bounds)) = fragments
                    .iter()
                    .find(|(range, _)| range.start == 2 && range.end == 7)
                else {
                    if self.stage_started.elapsed() < Duration::from_secs(2) {
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("audio card word bounds were not painted: {fragments:?}");
                };
                ensure!(
                    bounds.size.width > px(0.) && bounds.size.height > px(0.),
                    "audio card word bounds were empty: {bounds:?}"
                );
                let position = point(
                    bounds.left() + bounds.size.width / 2.,
                    bounds.top() + bounds.size.height / 2.,
                );
                self.pointer_diagnostics.push(json!({
                    "phase": "audio card word click",
                    "word": "first",
                    "bounds": {
                        "left": f32::from(bounds.left()),
                        "top": f32::from(bounds.top()),
                        "width": f32::from(bounds.size.width),
                        "height": f32::from(bounds.size.height)
                    },
                    "point": [f32::from(position.x), f32::from(position.y)]
                }));
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(position),
                        native_probe_input::MouseEvent::Up(position),
                    ],
                )?;
                Self::draw(window, cx);
            }
            33 => {
                let state = app.media.player.snapshot();
                let hit = state.path == self.word_click_path.to_string_lossy()
                    && !state.paused
                    && !state.eof
                    && state.position >= self.word_click_expected - 0.08
                    && state.position <= self.word_click_expected + 0.8;
                if !hit && self.stage_started.elapsed() < Duration::from_secs(3) {
                    return Ok(false);
                }
                let card = app
                    .current_card()
                    .context("audio card click fixture lost its card")?;
                ensure!(
                    hit && card.id == self.word_click_card
                        && !app.revealed
                        && matches!(
                            app.media.session.owner(),
                            Some(PlaybackOwner::Card { kind, id })
                                if kind == "clip" && id == &self.word_click_card
                        ),
                    "clicking an audio card word did not play from the subtitle time without flipping: card={:?}, revealed={}, position={}, paused={}, eof={}, path={}, expected={}",
                    card.id,
                    app.revealed,
                    state.position,
                    state.paused,
                    state.eof,
                    state.path,
                    self.word_click_expected
                );
                self.note(
                    "clicking an audio flashcard word plays from that subtitle position without flipping",
                );
                let spans = clip_marks::audio_card_word_spans(&app.lib, &card, state.duration);
                ensure!(
                    spans.len() == 3,
                    "active audio card click fixture lost its word spans: {spans:?}"
                );
                self.word_click_second_expected = spans[2].start;
                self.word_click_revision = state.load_revision;
                app.handle(Action::CardPlayWord(2), window, cx);
            }
            34 => {
                let state = app.media.player.snapshot();
                let hit = state.path == self.word_click_path.to_string_lossy()
                    && state.load_revision == self.word_click_revision
                    && !state.paused
                    && !state.eof
                    && state.position >= self.word_click_second_expected - 0.08
                    && state.position <= self.word_click_second_expected + 0.8;
                if !hit && self.stage_started.elapsed() < Duration::from_secs(3) {
                    return Ok(false);
                }
                let card = app
                    .current_card()
                    .context("active audio card click fixture lost its card")?;
                ensure!(
                    hit && card.id == self.word_click_card
                        && !app.revealed
                        && matches!(
                            app.media.session.owner(),
                            Some(PlaybackOwner::Card { kind, id })
                                if kind == "clip" && id == &self.word_click_card
                        ),
                    "clicking another word on an active audio card did not seek in place: card={:?}, revealed={}, position={}, paused={}, eof={}, revision={}, expected_revision={}, expected={}",
                    card.id,
                    app.revealed,
                    state.position,
                    state.paused,
                    state.eof,
                    state.load_revision,
                    self.word_click_revision,
                    self.word_click_second_expected
                );
                app.media.player.set("pause", "yes");
                self.note("clicking another audio flashcard word seeks the active clip in place");
                app.media.player.command(["seek", "2.92", "absolute+exact"]);
                app.media.player.set("pause", "no");
                self.started = Instant::now();
            }
            35 => {
                let state = app.media.player.snapshot();
                let at_end = state.eof
                    && state.position >= 2.9
                    && state.position <= 3.15
                    && state.path == self.word_click_path.to_string_lossy();
                if !at_end && self.started.elapsed() < Duration::from_secs(3) {
                    return Ok(false);
                }
                ensure!(
                    at_end,
                    "bounded audio card did not stop at card.end before EOF word test: position={}, eof={}, paused={}, path={}",
                    state.position,
                    state.eof,
                    state.paused,
                    state.path
                );
                self.note("bounded audio card reaches EOF at its saved end");
                self.word_click_revision = state.load_revision;
                app.handle(Action::CardPlayWord(1), window, cx);
                self.started = Instant::now();
            }
            36 => {
                let state = app.media.player.snapshot();
                let card = app
                    .current_card()
                    .context("EOF audio word fixture lost its card")?;
                let hit = state.load_revision > self.word_click_revision
                    && state.path == self.word_click_path.to_string_lossy()
                    && !state.paused
                    && !state.eof
                    && state.position >= self.word_click_expected - 0.08
                    && state.position <= self.word_click_expected + 0.8;
                if !hit && self.started.elapsed() < Duration::from_secs(3) {
                    return Ok(false);
                }
                ensure!(
                    hit && card.id == self.word_click_card
                        && !app.revealed
                        && matches!(
                            app.media.session.owner(),
                            Some(PlaybackOwner::Card { kind, id })
                                if kind == "clip" && id == &self.word_click_card
                        ),
                    "clicking a word after card EOF did not reopen playback at the word: position={}, paused={}, eof={}, revision={}, expected_revision={}, expected={}",
                    state.position,
                    state.paused,
                    state.eof,
                    state.load_revision,
                    self.word_click_revision + 1,
                    self.word_click_expected
                );
                self.note("clicking a word after card EOF reopens bounded playback at the word");
                app.media.player.command(["seek", "2.92", "absolute+exact"]);
                app.media.player.set("pause", "no");
                self.started = Instant::now();
            }
            37 => {
                let state = app.media.player.snapshot();
                let card = app
                    .current_card()
                    .context("reopened EOF audio word fixture lost its card")?;
                let overran = state.position > card.end + 0.2;
                let stopped = (state.eof || state.paused)
                    && state.position >= 2.9
                    && state.position <= card.end + 0.15;
                if !overran && !stopped && self.started.elapsed() < Duration::from_secs(3) {
                    return Ok(false);
                }
                ensure!(
                    !overran && stopped,
                    "word playback reopened after EOF overran its saved card end: position={}, card_end={}, eof={}, paused={}",
                    state.position,
                    card.end,
                    state.eof,
                    state.paused
                );
                self.note("word playback reopened after EOF still stops at card.end");
                app.cards[app.index].end = 0.9;
                app.handle(
                    Action::CardPlayMode(
                        clarora_gpui::flashcard_play_mode::FlashcardPlayMode::BlindThenReveal {
                            blind: 1,
                            reveal: 1,
                        },
                    ),
                    window,
                    cx,
                );
                self.started = Instant::now();
            }
            38 => {
                let state = app.media.player.snapshot();
                let card = app
                    .current_card()
                    .context("BlindThenReveal short card lost its card")?;
                let finished = state
                    .sentence_repeat
                    .as_ref()
                    .is_some_and(|repeat| repeat.finished)
                    && !app.card_blind_active_for(&card);
                if !finished && self.started.elapsed() < Duration::from_secs(6) {
                    return Ok(false);
                }
                ensure!(
                    finished
                        && app.card_play_mode
                            == clarora_gpui::flashcard_play_mode::FlashcardPlayMode::BlindThenReveal {
                                blind: 1,
                                reveal: 1
                            },
                    "BlindThenReveal repeat did not finish before the finished-word test: position={}, eof={}, finished={:?}, blind={}",
                    state.position,
                    state.eof,
                    state.sentence_repeat.as_ref().map(|repeat| repeat.finished),
                    app.card_blind_active_for(&card)
                );
                self.note("BlindThenReveal bounded repeat reaches its finished state");
                self.word_click_revision = state.load_revision;
                app.handle(Action::CardPlayWord(1), window, cx);
                self.started = Instant::now();
            }
            39 => {
                let state = app.media.player.snapshot();
                let card = app
                    .current_card()
                    .context("finished BlindThenReveal word fixture lost its card")?;
                let spans = clip_marks::audio_card_word_spans(&app.lib, &card, state.duration);
                let expected = spans.get(1).context("missing second word span")?.start;
                let hit = state.load_revision > self.word_click_revision
                    && state.path == self.word_click_path.to_string_lossy()
                    && !state.paused
                    && !state.eof
                    && state.position >= expected - 0.08
                    && state.position <= expected + 0.7
                    && !app.card_blind_active_for(&card);
                if !hit && self.started.elapsed() < Duration::from_secs(3) {
                    return Ok(false);
                }
                ensure!(
                    hit && card.id == self.word_click_card
                        && matches!(
                            app.media.session.owner(),
                            Some(PlaybackOwner::Card { kind, id })
                                if kind == "clip" && id == &self.word_click_card
                        ),
                    "clicking a word after finished BlindThenReveal did not replay from the word without re-masking: position={}, paused={}, eof={}, revision={}, expected_revision={}, expected={}, blind={}",
                    state.position,
                    state.paused,
                    state.eof,
                    state.load_revision,
                    self.word_click_revision + 1,
                    expected,
                    app.card_blind_active_for(&card)
                );
                self.note(
                    "clicking a word after finished BlindThenReveal replays bounded audio without re-masking",
                );
                app.media.player.command(["seek", "0.84", "absolute+exact"]);
                app.media.player.set("pause", "no");
                self.started = Instant::now();
            }
            40 => {
                let state = app.media.player.snapshot();
                let card = app
                    .current_card()
                    .context("finished BlindThenReveal overrun fixture lost its card")?;
                let overran = state.position > card.end + 0.15;
                let stopped = (state.eof || state.paused)
                    && state.position >= 0.8
                    && state.position <= card.end + 0.12;
                if !overran && !stopped && self.started.elapsed() < Duration::from_secs(3) {
                    return Ok(false);
                }
                ensure!(
                    !overran && stopped && !app.card_blind_active_for(&card),
                    "finished BlindThenReveal word replay overran card.end or re-masked text: position={}, card_end={}, eof={}, paused={}, blind={}",
                    state.position,
                    card.end,
                    state.eof,
                    state.paused,
                    app.card_blind_active_for(&card)
                );
                self.note(
                    "finished BlindThenReveal word replay stops at card.end and stays visible",
                );
                app.handle(
                    Action::CardPlayMode(
                        clarora_gpui::flashcard_play_mode::FlashcardPlayMode::Loop,
                    ),
                    window,
                    cx,
                );
                self.started = Instant::now();
            }
            41 => {
                let state = app.media.player.snapshot();
                let ready = state.path == self.word_click_path.to_string_lossy()
                    && state.duration > 0.
                    && !state.paused
                    && !state.eof
                    && state
                        .sentence_repeat
                        .as_ref()
                        .is_some_and(|repeat| !repeat.finished);
                if !ready && self.started.elapsed() < Duration::from_secs(3) {
                    return Ok(false);
                }
                ensure!(
                    ready
                        && app.card_play_mode
                            == clarora_gpui::flashcard_play_mode::FlashcardPlayMode::Loop,
                    "Loop audio card did not start its repeat before the word click: position={}, paused={}, eof={}, repeat={:?}",
                    state.position,
                    state.paused,
                    state.eof,
                    state
                        .sentence_repeat
                        .as_ref()
                        .map(|repeat| repeat.request_id)
                );
                let card = app
                    .current_card()
                    .context("Loop word fixture lost its card")?;
                let spans = clip_marks::audio_card_word_spans(&app.lib, &card, state.duration);
                self.word_click_second_expected =
                    spans.get(2).context("missing third word span")?.start;
                self.word_click_revision = state.load_revision;
                self.word_loop_request = state.sentence_repeat.as_ref().unwrap().request_id;
                app.handle(Action::CardPlayWord(2), window, cx);
                self.started = Instant::now();
            }
            42 => {
                let state = app.media.player.snapshot();
                let hit = state.load_revision == self.word_click_revision
                    && state.path == self.word_click_path.to_string_lossy()
                    && !state.paused
                    && !state.eof
                    && state.sentence_repeat.as_ref().is_some_and(|repeat| {
                        !repeat.finished && repeat.request_id != self.word_loop_request
                    })
                    && state.position >= self.word_click_second_expected - 0.12
                    && state.position <= self.word_click_second_expected + 0.55;
                if !hit && self.started.elapsed() < Duration::from_secs(3) {
                    return Ok(false);
                }
                ensure!(
                    hit && app.card_play_mode
                        == clarora_gpui::flashcard_play_mode::FlashcardPlayMode::Loop,
                    "Loop active word click did not install one fresh repeat at the clicked word: position={}, expected={}, paused={}, eof={}, revision={}, expected_revision={}, repeat={:?}, old_request={}",
                    state.position,
                    self.word_click_second_expected,
                    state.paused,
                    state.eof,
                    state.load_revision,
                    self.word_click_revision,
                    state
                        .sentence_repeat
                        .as_ref()
                        .map(|repeat| repeat.request_id),
                    self.word_loop_request
                );
                self.note(
                    "Loop active word click keeps the loaded clip and restarts repeat at the word",
                );
                app.handle(
                    Action::CardPlayMode(
                        clarora_gpui::flashcard_play_mode::FlashcardPlayMode::ChineseFirst,
                    ),
                    window,
                    cx,
                );
                self.started = Instant::now();
            }
            43 => {
                let state = app.media.player.snapshot();
                let ready = state.path == self.word_click_path.to_string_lossy()
                    && state.duration > 0.
                    && state.paused
                    && !app.revealed
                    && app
                        .current_card()
                        .is_some_and(|card| !card.back.trim().is_empty());
                if !ready && self.started.elapsed() < Duration::from_secs(3) {
                    return Ok(false);
                }
                ensure!(
                    ready
                        && app.card_play_mode
                            == clarora_gpui::flashcard_play_mode::FlashcardPlayMode::ChineseFirst,
                    "ChineseFirst hidden card was not ready for the word click guard: paused={}, revealed={}, duration={}",
                    state.paused,
                    app.revealed,
                    state.duration
                );
                self.word_click_revision = state.load_revision;
                self.paused_position = state.position;
                app.handle(Action::CardPlayWord(1), window, cx);
                self.started = Instant::now();
            }
            44 => {
                let state = app.media.player.snapshot();
                ensure!(
                    state.load_revision == self.word_click_revision
                        && state.paused
                        && (state.position - self.paused_position).abs() < 0.05
                        && app.status.contains("翻面"),
                    "ChineseFirst hidden card accepted a word click or changed playback: paused={}, position={}, revision={}, expected_revision={}, status={:?}",
                    state.paused,
                    state.position,
                    state.load_revision,
                    self.word_click_revision,
                    app.status
                );
                self.note("ChineseFirst unrevealed card rejects word playback before flip");
                app.media.player.set("pause", "yes");
                app.card_play_mode = self.original_play_mode;
                app.lib
                    .set_setting("flashcard_play_mode", &self.original_play_mode.serialize())?;
                ensure!(
                    !app.revealed,
                    "ChineseFirst hidden guard fixture was already revealed before note setup"
                );
                app.handle(Action::Flip, window, cx);
                ensure!(
                    app.revealed,
                    "restoring original play mode did not reveal the card for note edit probe"
                );
                app.media.player.set("pause", "yes");
                reset_note_probe();
                if app.card_notes.open {
                    app.handle(Action::CardNoteToggle, window, cx);
                }
                // Opening the panel must scroll the editor into the viewport
                // instead of leaving it below the fold.
                app.handle(Action::CardNoteToggle, window, cx);
                ensure!(
                    app.card_notes.open && app.revealed,
                    "note panel did not open on the revealed card for note edit probe"
                );
                app.set(
                    crate::InputKey::CardNote,
                    "mineral exploration → 矿产勘探",
                    window,
                    cx,
                );
                app.handle(Action::CardNoteSave, window, cx);
                let card = app.current_card().context("note edit fixture lost card")?;
                ensure!(
                    clarora_gpui::annotations::load_card_note(&app.lib, &card.kind, &card.id)?
                        == "mineral exploration → 矿产勘探",
                    "note fixture was not saved"
                );
                app.assistant.offer = None;
                app.set(crate::InputKey::CardAnnotationQuote, "A first", window, cx);
                app.set(
                    crate::InputKey::CardAnnotationNote,
                    "craftsmanship required to produce…\n制作……所需的工艺",
                    window,
                    cx,
                );
                app.handle(Action::CardAnnotationSave, window, cx);
                cx.notify();
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            45 => {
                if !self.settled() {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    app.card_notes.annotations.len() == 1,
                    "annotation fixture was not saved: {:?}, status={:?}",
                    app.card_notes.annotations,
                    app.status
                );
                let panel = app
                    .card_notes
                    .panel_bounds
                    .borrow()
                    .context("notes panel bounds were not recorded")?;
                let scroll = app.page_scroll.bounds();
                ensure!(
                    panel.top() < scroll.bottom() && panel.bottom() > scroll.top(),
                    "opening notes panel did not scroll it into view: panel={panel:?}, scroll={scroll:?}, offset={:?}",
                    app.page_scroll.offset()
                );
                let bounds = app
                    .inputs
                    .textarea(crate::InputKey::CardNote)
                    .update(cx, |state, _| state.text_bounds())
                    .context("card note textarea has no painted bounds")?;
                ensure!(
                    bounds.top() >= scroll.top() && bounds.bottom() <= scroll.bottom(),
                    "card note textarea is not visible after opening notes: bounds={bounds:?}, scroll={scroll:?}, panel={panel:?}, offset={:?}",
                    app.page_scroll.offset()
                );
                self.note("opening the card notes panel scrolls the editor into the viewport");
                let position = point(bounds.right() - px(24.), bounds.top() + px(14.));
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(position),
                        native_probe_input::MouseEvent::Up(position),
                    ],
                )?;
                self.started = Instant::now();
            }
            46 => {
                if !self.settled() {
                    return Ok(false);
                }
                let focus = app
                    .inputs
                    .textarea(crate::InputKey::CardNote)
                    .read(cx)
                    .focus_handle(cx);
                ensure!(
                    focus.is_focused(window),
                    "clicking card note textarea did not focus it: focused={:?}, expected={:?}",
                    window.focused(cx).map(|h| format!("{:?}", h)),
                    format!("{:?}", focus)
                );
                Self::keys(window, cx, &["backspace"]);
                self.started = Instant::now();
            }
            47 => {
                if !self.settled() {
                    return Ok(false);
                }
                let value = app.value(crate::InputKey::CardNote, cx);
                ensure!(
                    value != "mineral exploration → 矿产勘探"
                        && value.starts_with("mineral exploration"),
                    "backspace in saved Chinese card note did not modify the textarea: {value:?}"
                );
                click_center(
                    window,
                    cx,
                    note_bounds("note-save")?,
                    "card note save button",
                )?;
                self.started = Instant::now();
            }
            48 => {
                if !self.settled() {
                    return Ok(false);
                }
                let value = app.value(crate::InputKey::CardNote, cx);
                let card = app.current_card().context("note edit fixture lost card")?;
                ensure!(
                    clarora_gpui::annotations::load_card_note(&app.lib, &card.kind, &card.id)?
                        == value,
                    "clicking save after editing card note did not persist the change: input={value:?}, stored={:?}, status={:?}",
                    clarora_gpui::annotations::load_card_note(&app.lib, &card.kind, &card.id)?,
                    app.status
                );
                self.note("editing a saved Chinese card note with Backspace and clicking save persists it");
                let bounds = app
                    .inputs
                    .textarea(crate::InputKey::CardNote)
                    .update(cx, |state, _| state.text_bounds())
                    .context("card note textarea lost painted bounds")?;
                let position = point(bounds.right() - px(24.), bounds.top() + px(14.));
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(position),
                        native_probe_input::MouseEvent::Up(position),
                    ],
                )?;
                self.started = Instant::now();
            }
            49 => {
                if !self.settled() {
                    return Ok(false);
                }
                Self::keys(window, cx, &["cmd-a", "backspace"]);
                self.started = Instant::now();
            }
            50 => {
                if !self.settled() {
                    return Ok(false);
                }
                ensure!(
                    app.value(crate::InputKey::CardNote, cx).is_empty(),
                    "select-all backspace could not clear card note textarea: {:?}",
                    app.value(crate::InputKey::CardNote, cx)
                );
                click_center(
                    window,
                    cx,
                    note_bounds("note-save")?,
                    "card note save button",
                )?;
                self.started = Instant::now();
            }
            51 => {
                if !self.settled() {
                    return Ok(false);
                }
                let card = app.current_card().context("note edit fixture lost card")?;
                ensure!(
                    clarora_gpui::annotations::load_card_note(&app.lib, &card.kind, &card.id)?
                        .is_empty()
                        && app.card_notes.note.is_empty(),
                    "clearing card note via real textarea input and save button did not delete stored note: stored={:?}, cache={:?}, status={:?}",
                    clarora_gpui::annotations::load_card_note(&app.lib, &card.kind, &card.id)?,
                    app.card_notes.note,
                    app.status
                );
                self.note("clearing a saved card note and clicking save deletes the stored note");
                ensure!(
                    app.card_notes.annotations.len() == 1,
                    "annotation fixture missing before edit click: {:?}",
                    app.card_notes.annotations
                );
                click_center(
                    window,
                    cx,
                    note_bounds("annotation-edit")?,
                    "annotation edit button",
                )?;
                self.started = Instant::now();
            }
            52 => {
                if !self.settled() {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    app.card_notes.editing_annotation.is_some() && app.card_notes.adding_annotation,
                    "clicking annotation edit button did not open edit form: editing={:?}, adding={}, status={:?}",
                    app.card_notes.editing_annotation,
                    app.card_notes.adding_annotation,
                    app.status
                );
                ensure!(
                    app.value(crate::InputKey::CardAnnotationQuote, cx) == "A first"
                        && app
                            .value(crate::InputKey::CardAnnotationNote, cx)
                            .contains("制作……所需的工艺"),
                    "annotation edit form did not load the saved quote/note: quote={:?}, note={:?}",
                    app.value(crate::InputKey::CardAnnotationQuote, cx),
                    app.value(crate::InputKey::CardAnnotationNote, cx),
                );
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            53 => {
                if !self.settled() {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let scroll = app.page_scroll.bounds();
                let form_delete = note_bounds("annotation-form-delete")?;
                ensure!(
                    f32::from(px(form_delete[3])) <= f32::from(scroll.bottom())
                        && f32::from(px(form_delete[1])) >= f32::from(scroll.top()),
                    "annotation edit form was not scrolled into view: delete_bounds={form_delete:?}, scroll={scroll:?}, offset={:?}",
                    app.page_scroll.offset()
                );
                let bounds = app
                    .inputs
                    .textarea(crate::InputKey::CardAnnotationNote)
                    .update(cx, |state, _| state.text_bounds())
                    .context("annotation note textarea has no painted bounds")?;
                let position = point(bounds.right() - px(12.), bounds.bottom() - px(10.));
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(position),
                        native_probe_input::MouseEvent::Up(position),
                    ],
                )?;
                self.started = Instant::now();
            }
            54 => {
                if !self.settled() {
                    return Ok(false);
                }
                let focus = app
                    .inputs
                    .textarea(crate::InputKey::CardAnnotationNote)
                    .read(cx)
                    .focus_handle(cx);
                ensure!(
                    focus.is_focused(window),
                    "clicking annotation note textarea did not focus it: focused={:?}, expected={:?}",
                    window.focused(cx).map(|h| format!("{:?}", h)),
                    format!("{:?}", focus)
                );
                Self::keys(window, cx, &["backspace"]);
                self.started = Instant::now();
            }
            55 => {
                if !self.settled() {
                    return Ok(false);
                }
                let value = app.value(crate::InputKey::CardAnnotationNote, cx);
                ensure!(
                    value != "craftsmanship required to produce…\n制作……所需的工艺",
                    "backspace in annotation note textarea did not modify it: {value:?}"
                );
                click_center(
                    window,
                    cx,
                    note_bounds("annotation-save")?,
                    "annotation save button",
                )?;
                self.started = Instant::now();
            }
            56 => {
                if !self.settled() {
                    return Ok(false);
                }
                ensure!(
                    app.card_notes.editing_annotation.is_none()
                        && !app.card_notes.adding_annotation
                        && app.card_notes.annotations.len() == 1
                        && app.card_notes.annotations[0].note
                            != "craftsmanship required to produce…\n制作……所需的工艺",
                    "clicking annotation save did not persist the edited note: editing={:?}, adding={}, annotations={:?}, status={:?}",
                    app.card_notes.editing_annotation,
                    app.card_notes.adding_annotation,
                    app.card_notes.annotations,
                    app.status
                );
                self.note(
                    "editing a saved annotation note with Backspace and clicking save persists it",
                );
                click_center(
                    window,
                    cx,
                    note_bounds("annotation-delete")?,
                    "annotation delete button",
                )?;
                self.started = Instant::now();
            }
            57 => {
                if !self.settled() {
                    return Ok(false);
                }
                ensure!(
                    app.card_notes.annotations.is_empty(),
                    "clicking annotation delete button did not remove annotation: {:?}, status={:?}",
                    app.card_notes.annotations,
                    app.status
                );
                self.note("annotation delete button responds to a real mouse click after editing");
                // Prepare the preview body click test with a saved note on the
                // revealed card.
                if !app.card_notes.open {
                    app.handle(Action::CardNoteToggle, window, cx);
                }
                app.set(crate::InputKey::CardNote, "preview edit note", window, cx);
                app.handle(Action::CardNoteSave, window, cx);
                app.handle(Action::CardNoteToggle, window, cx);
                app.revealed = true;
                app.page_scroll.set_offset(point(px(0.), px(0.)));
                app.assistant.offer = None;
                cx.notify();
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            58 => {
                if !self.settled() {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    !app.card_notes.open
                        && app.revealed
                        && app.card_notes.note == "preview edit note",
                    "preview fixture state wrong: open={}, revealed={}, note={:?}",
                    app.card_notes.open,
                    app.revealed,
                    app.card_notes.note
                );
                let edit = note_bounds("preview-edit")?;
                let body = point(px(edit[0] - 80.), px((edit[1] + edit[3]) / 2.));
                ensure!(
                    f32::from(body.x) > 0. && f32::from(body.y) > 0.,
                    "preview body point invalid: {body:?}"
                );
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(body),
                        native_probe_input::MouseEvent::Up(body),
                    ],
                )?;
                self.started = Instant::now();
            }
            59 => {
                if !self.settled() || self.started.elapsed() < Duration::from_millis(350) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let focus = app
                    .inputs
                    .textarea(crate::InputKey::CardNote)
                    .read(cx)
                    .focus_handle(cx);
                let bounds = app
                    .inputs
                    .textarea(crate::InputKey::CardNote)
                    .update(cx, |state, _| state.text_bounds())
                    .context("preview edit card note textarea has no bounds")?;
                let scroll = app.page_scroll.bounds();
                ensure!(
                    app.card_notes.open
                        && app.revealed
                        && focus.is_focused(window)
                        && bounds.top() >= scroll.top()
                        && bounds.bottom() <= scroll.bottom(),
                    "clicking the note preview did not open a visible focused editor without flipping: open={}, revealed={}, focused={}, bounds={bounds:?}, scroll={scroll:?}, offset={:?}, status={:?}",
                    app.card_notes.open,
                    app.revealed,
                    focus.is_focused(window),
                    app.page_scroll.offset(),
                    app.status
                );
                self.note("clicking the note preview opens and focuses the visible editor without flipping the card");
                app.handle(Action::CardNoteToggle, window, cx);
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            60 => {
                if !self.settled() {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                click_center(
                    window,
                    cx,
                    note_bounds("preview-edit")?,
                    "preview edit button",
                )?;
                self.started = Instant::now();
            }
            61 => {
                if !self.settled() || self.started.elapsed() < Duration::from_millis(350) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let focus = app
                    .inputs
                    .textarea(crate::InputKey::CardNote)
                    .read(cx)
                    .focus_handle(cx);
                ensure!(
                    app.card_notes.open && app.revealed && focus.is_focused(window),
                    "clicking preview edit button did not open focused editor without flipping: open={}, revealed={}, focused={}, status={:?}",
                    app.card_notes.open,
                    app.revealed,
                    focus.is_focused(window),
                    app.status
                );
                self.note("clicking the preview edit button opens and focuses the editor without flipping");
                click_center(
                    window,
                    cx,
                    note_bounds("note-delete")?,
                    "delete note button",
                )?;
                self.started = Instant::now();
            }
            62 => {
                if !self.settled() {
                    return Ok(false);
                }
                let card = app
                    .current_card()
                    .context("note delete fixture lost card")?;
                ensure!(
                    app.card_notes.note.is_empty()
                        && app.value(crate::InputKey::CardNote, cx).is_empty()
                        && clarora_gpui::annotations::load_card_note(
                            &app.lib, &card.kind, &card.id
                        )?
                        .is_empty()
                        && app.status.contains("删除"),
                    "clicking delete note button did not remove the saved note: cache={:?}, input={:?}, stored={:?}, status={:?}",
                    app.card_notes.note,
                    app.value(crate::InputKey::CardNote, cx),
                    clarora_gpui::annotations::load_card_note(&app.lib, &card.kind, &card.id)?,
                    app.status
                );
                self.note(
                    "clicking the delete note button removes the saved note and clears the editor",
                );
                // Create a phrase annotation, close notes, then click the
                // underlined word on the card to edit it.
                ensure!(
                    app.card_notes.loaded_target.as_deref()
                        == Some(
                            clarora_gpui::annotations::card_target_id(&card.kind, &card.id)
                                .as_str()
                        ),
                    "note delete fixture lost loaded target"
                );
                app.set(crate::InputKey::CardAnnotationQuote, "first", window, cx);
                app.set(
                    crate::InputKey::CardAnnotationNote,
                    "phrase note",
                    window,
                    cx,
                );
                app.handle(Action::CardAnnotationSave, window, cx);
                ensure!(
                    app.card_notes.annotations.len() == 1,
                    "annotation setup failed: {:?}, status={:?}",
                    app.card_notes.annotations,
                    app.status
                );
                app.handle(Action::CardNoteToggle, window, cx);
                app.revealed = true;
                app.page_scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            63 => {
                if !self.settled() {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let fragments = app
                    .subtitle_text
                    .borrow()
                    .probe_fragments(subtitle_text_ui::Surface::Card);
                let Some((_, bounds)) = fragments
                    .iter()
                    .find(|(range, _)| range.start == 2 && range.end == 7)
                else {
                    if self.started.elapsed() < Duration::from_secs(2) {
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("underlined card word bounds were not painted: {fragments:?}");
                };
                let at = point(
                    bounds.left() + bounds.size.width / 2.,
                    bounds.top() + bounds.size.height / 2.,
                );
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(at),
                        native_probe_input::MouseEvent::Up(at),
                    ],
                )?;
                self.started = Instant::now();
            }
            64 => {
                if !self.settled() || self.started.elapsed() < Duration::from_millis(350) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let quote_focus = app.inputs[crate::InputKey::CardAnnotationQuote]
                    .read(cx)
                    .focus_handle(cx);
                let scroll = app.page_scroll.bounds();
                let delete = note_bounds("annotation-form-delete")?;
                ensure!(
                    app.card_notes.open
                        && app.card_notes.editing_annotation.is_some()
                        && quote_focus.is_focused(window)
                        && f32::from(px(delete[3])) <= f32::from(scroll.bottom())
                        && f32::from(px(delete[1])) >= f32::from(scroll.top()),
                    "clicking the underlined card phrase did not open a visible edit form: open={}, editing={:?}, quote_focused={}, delete={delete:?}, scroll={scroll:?}, offset={:?}, status={:?}",
                    app.card_notes.open,
                    app.card_notes.editing_annotation,
                    quote_focus.is_focused(window),
                    app.page_scroll.offset(),
                    app.status
                );
                self.note(
                    "clicking an underlined phrase opens and scrolls to the annotation editor",
                );
                click_center(window, cx, delete, "annotation form delete button")?;
                self.started = Instant::now();
            }
            65 => {
                if !self.settled() {
                    return Ok(false);
                }
                let card = app
                    .current_card()
                    .context("annotation form delete lost card")?;
                let stored =
                    clarora_gpui::annotations::list_for_card(&app.lib, &card.kind, &card.id)?;
                ensure!(
                    app.card_notes.annotations.is_empty()
                        && stored.1.is_empty()
                        && app.card_notes.editing_annotation.is_none()
                        && !app.card_notes.adding_annotation,
                    "annotation form delete button did not remove the annotation: cache={:?}, stored={:?}, editing={:?}, status={:?}",
                    app.card_notes.annotations,
                    stored.1,
                    app.card_notes.editing_annotation,
                    app.status
                );
                self.note(
                    "clicking delete inside the annotation editor removes the saved annotation",
                );
                app.assistant.offer = None;
                app.subtitle_text.borrow_mut().clear();
                if app.card_notes.open {
                    app.handle(Action::CardNoteToggle, window, cx);
                }
                app.revealed = false;
                app.page_scroll.set_offset(point(px(0.), px(0.)));
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            66 => {
                if !self.settled() {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let card = app
                    .current_card()
                    .context("flashcard selection fixture lost card")?;
                ensure!(
                    !app.revealed && !app.card_notes.open && card.front == "A first sentence.",
                    "flashcard selection fixture state wrong: revealed={}, notes_open={}, front={:?}",
                    app.revealed,
                    app.card_notes.open,
                    card.front
                );
                let fragments = app
                    .subtitle_text
                    .borrow()
                    .probe_fragments(subtitle_text_ui::Surface::Card);
                let Some((_, bounds)) = fragments
                    .iter()
                    .find(|(range, _)| range.start == 2 && range.end == 7)
                else {
                    if self.started.elapsed() < Duration::from_secs(2) {
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("flashcard word was not painted for selection: {fragments:?}");
                };
                let y = bounds.top() + bounds.size.height / 2.;
                let start = point(bounds.left() + px(1.), y);
                let end = point(bounds.right() + px(2.), y);
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(start),
                        native_probe_input::MouseEvent::Drag(end),
                        native_probe_input::MouseEvent::Up(end),
                    ],
                )?;
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            67 => {
                if self.started.elapsed() < Duration::from_millis(250) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let selected = app.subtitle_text.borrow().selection_text();
                ensure!(
                    selected.trim() == "first",
                    "flashcard drag did not select the exact word: {selected:?}"
                );
                let (reference, _) = app
                    .assistant
                    .offer
                    .as_ref()
                    .context("flashcard selection did not produce the floating action bar")?;
                ensure!(
                    reference.text.trim() == "first"
                        && reference.kind == clarora_gpui::assistant::ReferenceKind::Plain,
                    "flashcard selection did not produce a plain card reference: {reference:?}"
                );
                ensure!(
                    app.selection_offer(window, cx).is_some(),
                    "flashcard selection floating action bar was not rendered"
                );
                ensure!(
                    app.dictionary.info.is_some(),
                    "dictionary fixture was not imported for flashcard selection test"
                );
                self.note("unrevealed flashcard selection opens the floating bar with dictionary and AI actions");
                click_selection_offer(app, 0, 4, window, cx)?;
                self.started = Instant::now();
            }
            68 => {
                if app.dictionary.lookup.is_none()
                    && self.started.elapsed() < Duration::from_secs(2)
                {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let lookup = app
                    .dictionary
                    .lookup
                    .as_ref()
                    .context("flashcard floating bar dictionary button did not open lookup")?;
                ensure!(
                    lookup.found
                        && lookup.query == "first"
                        && lookup.html.contains("coming before all others"),
                    "flashcard dictionary lookup returned wrong entry: query={:?} found={} html={}",
                    lookup.query,
                    lookup.found,
                    lookup.html
                );
                ensure!(
                    app.dictionary_lookup_view(window, cx).is_some(),
                    "flashcard dictionary overlay was not rendered"
                );
                self.note("flashcard floating bar dictionary button looks up the selected word");
                app.handle(Action::DictionaryClose, window, cx);
                ensure!(
                    app.dictionary.lookup.is_none()
                        && app.subtitle_text.borrow().selection_text().trim() == "first"
                        && app.assistant.offer.is_some(),
                    "dictionary close cleared the flashcard selection or its action bar"
                );
                app.handle(
                    Action::CardAnnotationFromSelection("first".into()),
                    window,
                    cx,
                );
                ensure!(
                    !app.card_notes.open && app.status.contains("请先翻面再添加批注"),
                    "unrevealed flashcard selection accepted annotation: open={}, adding={}, status={:?}",
                    app.card_notes.open,
                    app.card_notes.adding_annotation,
                    app.status
                );
                app.handle(Action::CardAnnotationAdd, window, cx);
                ensure!(
                    !app.card_notes.open && app.status.contains("请先翻面再添加批注"),
                    "unrevealed flashcard accepted manual annotation: open={}, adding={}, status={:?}",
                    app.card_notes.open,
                    app.card_notes.adding_annotation,
                    app.status
                );
                self.note("unrevealed flashcard rejects annotation until the answer is revealed");
                app.handle(Action::Flip, window, cx);
                ensure!(app.revealed, "flipping the flashcard for annotation failed");
                app.assistant.offer = None;
                app.subtitle_text.borrow_mut().clear();
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            69 => {
                if self.started.elapsed() < Duration::from_millis(300) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let card = app
                    .current_card()
                    .context("revealed flashcard selection lost card")?;
                ensure!(
                    app.revealed && !app.card_notes.open && card.front == "A first sentence.",
                    "revealed flashcard selection fixture state wrong: revealed={}, notes_open={}",
                    app.revealed,
                    app.card_notes.open
                );
                let fragments = app
                    .subtitle_text
                    .borrow()
                    .probe_fragments(subtitle_text_ui::Surface::Card);
                let Some((_, bounds)) = fragments
                    .iter()
                    .find(|(range, _)| range.start == 2 && range.end == 7)
                else {
                    if self.started.elapsed() < Duration::from_secs(2) {
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("revealed flashcard word was not painted: {fragments:?}");
                };
                let y = bounds.top() + bounds.size.height / 2.;
                let start = point(bounds.left() + px(1.), y);
                let end = point(bounds.right() + px(2.), y);
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(start),
                        native_probe_input::MouseEvent::Drag(end),
                        native_probe_input::MouseEvent::Up(end),
                    ],
                )?;
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            70 => {
                if self.started.elapsed() < Duration::from_millis(250) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let selected = app.subtitle_text.borrow().selection_text();
                ensure!(
                    selected.trim() == "first",
                    "revealed flashcard drag did not select the exact word: {selected:?}"
                );
                ensure!(
                    app.selection_offer(window, cx).is_some(),
                    "revealed flashcard selection floating action bar was not rendered"
                );
                click_selection_offer(app, 4, 5, window, cx)?;
                self.started = Instant::now();
            }
            71 => {
                if self.started.elapsed() < Duration::from_millis(250) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    app.card_notes.open
                        && app.card_notes.adding_annotation
                        && app.card_notes.editing_annotation.is_none(),
                    "flashcard floating bar annotation button did not open the add form: open={}, adding={}, editing={:?}, status={:?}",
                    app.card_notes.open,
                    app.card_notes.adding_annotation,
                    app.card_notes.editing_annotation,
                    app.status
                );
                ensure!(
                    app.value(crate::InputKey::CardAnnotationQuote, cx).trim() == "first",
                    "flashcard annotation form did not prefill the selected word: {:?}",
                    app.value(crate::InputKey::CardAnnotationQuote, cx)
                );
                app.set(
                    crate::InputKey::CardAnnotationNote,
                    "flashcard phrase note",
                    window,
                    cx,
                );
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            72 => {
                if self.started.elapsed() < Duration::from_millis(350) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    note_probe_bounds("annotation-save").is_some(),
                    "flashcard annotation save button was not painted"
                );
                click_center(
                    window,
                    cx,
                    note_bounds("annotation-save")?,
                    "flashcard annotation save button",
                )?;
                self.started = Instant::now();
            }
            73 => {
                if !self.settled() {
                    return Ok(false);
                }
                let card = app
                    .current_card()
                    .context("flashcard annotation save lost card")?;
                let stored =
                    clarora_gpui::annotations::list_for_card(&app.lib, &card.kind, &card.id)?;
                ensure!(
                    app.card_notes
                        .annotations
                        .iter()
                        .any(|annotation| annotation.quote == "first"
                            && annotation.note == "flashcard phrase note")
                        && stored.1.iter().any(|annotation| {
                            annotation.quote == "first"
                                && annotation.note == "flashcard phrase note"
                        }),
                    "flashcard floating bar annotation was not saved: cache={:?}, stored={:?}, status={:?}",
                    app.card_notes.annotations,
                    stored.1,
                    app.status
                );
                self.note("flashcard selection floating bar annotation saves a phrase note from the selected word");
                if app.card_notes.open {
                    app.handle(Action::CardNoteToggle, window, cx);
                }
                app.assistant.offer = None;
                app.subtitle_text.borrow_mut().clear();
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            74 => {
                if self.started.elapsed() < Duration::from_millis(300) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let fragments = app
                    .subtitle_text
                    .borrow()
                    .probe_fragments(subtitle_text_ui::Surface::Card);
                let Some((_, bounds)) = fragments
                    .iter()
                    .find(|(range, _)| range.start == 2 && range.end == 7)
                else {
                    if self.started.elapsed() < Duration::from_secs(2) {
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("flashcard word was not painted for AI quote: {fragments:?}");
                };
                let y = bounds.top() + bounds.size.height / 2.;
                let start = point(bounds.left() + px(1.), y);
                let end = point(bounds.right() + px(2.), y);
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(start),
                        native_probe_input::MouseEvent::Drag(end),
                        native_probe_input::MouseEvent::Up(end),
                    ],
                )?;
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            75 => {
                if self.started.elapsed() < Duration::from_millis(250) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    app.selection_offer(window, cx).is_some(),
                    "flashcard selection bar missing before AI quote"
                );
                click_selection_offer(app, 2, 5, window, cx)?;
                self.started = Instant::now();
            }
            76 => {
                if !self.settled() {
                    return Ok(false);
                }
                ensure!(
                    app.assistant_open
                        && app
                            .assistant
                            .references
                            .iter()
                            .any(|reference| reference.text.trim() == "first")
                        && !app.tasks.foreground.is_running()
                        && !app.chat.running,
                    "flashcard floating bar Ask AI did not quote the selected word without sending: open={}, refs={:?}, status={:?}",
                    app.assistant_open,
                    app.assistant.references,
                    app.status
                );
                self.note(
                    "flashcard floating bar Ask AI quotes the selected card word without sending",
                );
                while !app.assistant.references.is_empty() {
                    app.handle(Action::AssistantRemove(0), window, cx);
                }
                if app.assistant_open {
                    app.handle(Action::Assistant, window, cx);
                }
                app.handle(Action::CardNoteToggle, window, cx);
                ensure!(
                    app.card_notes.open,
                    "flashcard notes toggle did not reopen panel"
                );
                app.assistant.offer = None;
                app.subtitle_text.borrow_mut().clear();
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            77 => {
                if self.started.elapsed() < Duration::from_millis(350) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    note_probe_bounds("annotation-add").is_some(),
                    "flashcard add annotation button was not painted"
                );
                click_center(
                    window,
                    cx,
                    note_bounds("annotation-add")?,
                    "flashcard add annotation button",
                )?;
                self.started = Instant::now();
            }
            78 => {
                if self.started.elapsed() < Duration::from_millis(250) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    app.card_notes.open
                        && app.card_notes.adding_annotation
                        && app.card_notes.editing_annotation.is_none(),
                    "flashcard add annotation button did not open the add form: open={}, adding={}, editing={:?}, status={:?}",
                    app.card_notes.open,
                    app.card_notes.adding_annotation,
                    app.card_notes.editing_annotation,
                    app.status
                );
                app.set(crate::InputKey::CardAnnotationQuote, "sentence", window, cx);
                app.set(
                    crate::InputKey::CardAnnotationNote,
                    "manual note",
                    window,
                    cx,
                );
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            79 => {
                if self.started.elapsed() < Duration::from_millis(350) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    note_probe_bounds("annotation-save").is_some(),
                    "flashcard annotation save button was not painted for manual add"
                );
                click_center(
                    window,
                    cx,
                    note_bounds("annotation-save")?,
                    "flashcard manual annotation save button",
                )?;
                self.started = Instant::now();
            }
            80 => {
                if !self.settled() {
                    return Ok(false);
                }
                let card = app
                    .current_card()
                    .context("flashcard manual annotation save lost card")?;
                let stored =
                    clarora_gpui::annotations::list_for_card(&app.lib, &card.kind, &card.id)?;
                ensure!(
                    app.card_notes
                        .annotations
                        .iter()
                        .any(|annotation| annotation.quote == "sentence"
                            && annotation.note == "manual note")
                        && stored.1.iter().any(|annotation| {
                            annotation.quote == "sentence" && annotation.note == "manual note"
                        }),
                    "flashcard add annotation button did not save: cache={:?}, stored={:?}, status={:?}",
                    app.card_notes.annotations,
                    stored.1,
                    app.status
                );
                self.note(
                    "flashcard + add annotation button opens the form and saves a phrase note",
                );
                for annotation in &app.card_notes.annotations {
                    clarora_gpui::annotations::delete(&app.lib, &annotation.id)?;
                }
                app.assistant.offer = None;
                app.subtitle_text.borrow_mut().clear();
                app.lib.delete("clip_cards", &self.word_click_card)?;
                app.lib.delete(
                    "ai_records",
                    &format!("clip-origin:clip:{}", self.word_click_card),
                )?;
                if app.card_notes.open {
                    app.handle(Action::CardNoteToggle, window, cx);
                }
                app.handle(Action::Page("discover".into()), window, cx);
                self.started = Instant::now();
            }
            81 => {
                if app.page != "discover" || !app.cards_ready() || app.current_card().is_none() {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                if self.started.elapsed() < Duration::from_millis(250) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let index = app
                    .cards
                    .iter()
                    .position(|card| {
                        card.kind == "clip" && card.front.starts_with("A first sentence.")
                    })
                    .context(
                        "discover fixture has no segmented clip card with 'A first sentence.'",
                    )?;
                let card = app.cards[index].clone();
                self.discover_card = card.id.clone();
                app.index = index;
                app.revealed = false;
                app.card_notes.open = false;
                app.media.player.set("pause", "yes");
                app.assistant.offer = None;
                app.subtitle_text.borrow_mut().clear();
                app.page_scroll.set_offset(point(px(0.), px(0.)));
                window.focus(&app.focus, cx);
                cx.notify();
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            82 => {
                let card = app
                    .current_card()
                    .context("discover selection fixture lost card")?;
                ensure!(
                    app.page == "discover"
                        && card.id == self.discover_card
                        && !app.revealed
                        && !app.card_notes.open
                        && card.front.starts_with("A first sentence."),
                    "discover selection fixture state wrong: page={}, card={}, revealed={}, notes_open={}, front={:?}",
                    app.page,
                    card.id,
                    app.revealed,
                    app.card_notes.open,
                    card.front
                );
                let fragments = app
                    .subtitle_text
                    .borrow()
                    .probe_fragments(subtitle_text_ui::Surface::Card);
                let Some((_, bounds)) = fragments
                    .iter()
                    .find(|(range, _)| range.start == 2 && range.end == 7)
                else {
                    if self.started.elapsed() < Duration::from_secs(2) {
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "discover card word was not painted for selection: {fragments:?}"
                    );
                };
                let y = bounds.top() + bounds.size.height / 2.;
                let start = point(bounds.left() + px(1.), y);
                let end = point(bounds.right() + px(2.), y);
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(start),
                        native_probe_input::MouseEvent::Drag(end),
                        native_probe_input::MouseEvent::Up(end),
                    ],
                )?;
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            83 => {
                if self.started.elapsed() < Duration::from_millis(250) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let selected = app.subtitle_text.borrow().selection_text();
                ensure!(
                    selected.trim() == "first",
                    "discover drag did not select the exact word: {selected:?}"
                );
                let (reference, _) = app
                    .assistant
                    .offer
                    .as_ref()
                    .context("discover selection did not produce the floating action bar")?;
                ensure!(
                    reference.text.trim() == "first"
                        && reference.kind == clarora_gpui::assistant::ReferenceKind::Plain
                        && reference.source.as_deref()
                            == Some(format!("card:clip:{}", self.discover_card).as_str()),
                    "discover selection did not produce a card reference: {reference:?}"
                );
                ensure!(
                    app.selection_offer(window, cx).is_some(),
                    "discover selection floating action bar was not rendered"
                );
                ensure!(
                    app.dictionary.info.is_some(),
                    "dictionary fixture was not imported for discover selection test"
                );
                self.note(
                    "discover card selection opens the floating bar with dictionary and AI actions",
                );
                click_selection_offer(app, 0, 4, window, cx)?;
                self.started = Instant::now();
            }
            84 => {
                if app.dictionary.lookup.is_none()
                    && self.started.elapsed() < Duration::from_secs(2)
                {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let lookup = app
                    .dictionary
                    .lookup
                    .as_ref()
                    .context("discover floating bar dictionary button did not open lookup")?;
                ensure!(
                    lookup.found
                        && lookup.query == "first"
                        && lookup.html.contains("coming before all others"),
                    "discover dictionary lookup returned wrong entry: query={:?} found={} html={}",
                    lookup.query,
                    lookup.found,
                    lookup.html
                );
                ensure!(
                    app.dictionary_lookup_view(window, cx).is_some(),
                    "discover dictionary overlay was not rendered"
                );
                self.note("discover floating bar dictionary button looks up the selected word");
                app.handle(Action::DictionaryClose, window, cx);
                ensure!(
                    app.dictionary.lookup.is_none()
                        && app.subtitle_text.borrow().selection_text().trim() == "first"
                        && app.assistant.offer.is_some(),
                    "dictionary close cleared the discover selection or its action bar"
                );
                click_selection_offer(app, 1, 4, window, cx)?;
                self.started = Instant::now();
            }
            85 => {
                if self.started.elapsed() < Duration::from_millis(250) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let copied = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .unwrap_or_default();
                ensure!(
                    copied.trim() == "first",
                    "discover floating bar copy did not write the selected word: {copied:?}"
                );
                self.note("discover floating bar copy writes the selected word to the clipboard");
                app.handle(Action::Flip, window, cx);
                ensure!(
                    app.revealed,
                    "flipping the discover card for annotation failed"
                );
                app.assistant.offer = None;
                app.subtitle_text.borrow_mut().clear();
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            86 => {
                if self.started.elapsed() < Duration::from_millis(300) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let card = app
                    .current_card()
                    .context("revealed discover selection lost card")?;
                ensure!(
                    app.page == "discover"
                        && card.id == self.discover_card
                        && app.revealed
                        && !app.card_notes.open
                        && card.front.starts_with("A first sentence."),
                    "revealed discover selection fixture state wrong: page={}, card={}, revealed={}, notes_open={}",
                    app.page,
                    card.id,
                    app.revealed,
                    app.card_notes.open
                );
                let fragments = app
                    .subtitle_text
                    .borrow()
                    .probe_fragments(subtitle_text_ui::Surface::Card);
                let Some((_, bounds)) = fragments
                    .iter()
                    .find(|(range, _)| range.start == 2 && range.end == 7)
                else {
                    if self.started.elapsed() < Duration::from_secs(2) {
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("revealed discover word was not painted: {fragments:?}");
                };
                let y = bounds.top() + bounds.size.height / 2.;
                let start = point(bounds.left() + px(1.), y);
                let end = point(bounds.right() + px(2.), y);
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(start),
                        native_probe_input::MouseEvent::Drag(end),
                        native_probe_input::MouseEvent::Up(end),
                    ],
                )?;
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            87 => {
                if self.started.elapsed() < Duration::from_millis(250) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let selected = app.subtitle_text.borrow().selection_text();
                ensure!(
                    selected.trim() == "first",
                    "revealed discover drag did not select the exact word: {selected:?}"
                );
                ensure!(
                    app.selection_offer(window, cx).is_some(),
                    "revealed discover selection floating action bar was not rendered"
                );
                click_selection_offer(app, 4, 5, window, cx)?;
                self.started = Instant::now();
            }
            88 => {
                if self.started.elapsed() < Duration::from_millis(250) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    app.card_notes.open
                        && app.card_notes.adding_annotation
                        && app.card_notes.editing_annotation.is_none(),
                    "discover floating bar annotation button did not open the add form: open={}, adding={}, editing={:?}, status={:?}",
                    app.card_notes.open,
                    app.card_notes.adding_annotation,
                    app.card_notes.editing_annotation,
                    app.status
                );
                ensure!(
                    app.value(crate::InputKey::CardAnnotationQuote, cx).trim() == "first",
                    "discover annotation form did not prefill the selected word: {:?}",
                    app.value(crate::InputKey::CardAnnotationQuote, cx)
                );
                app.set(
                    crate::InputKey::CardAnnotationNote,
                    "discover phrase note",
                    window,
                    cx,
                );
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            89 => {
                if self.started.elapsed() < Duration::from_millis(350) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    note_probe_bounds("annotation-save").is_some(),
                    "discover annotation save button was not painted"
                );
                click_center(
                    window,
                    cx,
                    note_bounds("annotation-save")?,
                    "discover annotation save button",
                )?;
                self.started = Instant::now();
            }
            90 => {
                if !self.settled() {
                    return Ok(false);
                }
                let card = app
                    .current_card()
                    .context("discover annotation save lost card")?;
                let stored =
                    clarora_gpui::annotations::list_for_card(&app.lib, &card.kind, &card.id)?;
                ensure!(
                    app.card_notes
                        .annotations
                        .iter()
                        .any(|annotation| annotation.quote == "first"
                            && annotation.note == "discover phrase note")
                        && stored.1.iter().any(|annotation| {
                            annotation.quote == "first" && annotation.note == "discover phrase note"
                        }),
                    "discover selection annotation was not saved: cache={:?}, stored={:?}, status={:?}",
                    app.card_notes.annotations,
                    stored.1,
                    app.status
                );
                self.note(
                    "discover selection floating bar annotation saves a phrase note from the selected word",
                );
                for annotation in &app.card_notes.annotations {
                    clarora_gpui::annotations::delete(&app.lib, &annotation.id)?;
                }
                app.assistant.offer = None;
                app.subtitle_text.borrow_mut().clear();
                if app.card_notes.open {
                    app.handle(Action::CardNoteToggle, window, cx);
                }
                // The later selection scenarios can re-enable the global assistant
                // after the replay fixture has already restored its state.
                self.restore_assistant(app, window, cx);
                self.report(true, None)?;
                self.stage = 91;
                return Ok(true);
            }
            _ => return Ok(true),
        }
        self.advance();
        Ok(false)
    }
}
