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
// - R still replays or flips after the shortcut migration.
// - A card without media restarts the old player; fixture survives restoration.
// Blind-then-reveal failure scenarios specified before adding the mode:
// - Enter while blind flips the back instead of only lifting the mask.
// - Persisted mode strings or pass transitions disagree with the pure helpers.
// - Speed stepping escapes 0.50×–2.00× or keeps floating-point tails.
// Notes failure scenarios specified before adding notes acceptance:
// - Space/Enter/digits/arrows typed into the note input flip, replay or grade.
// - Collapsing the note panel leaves keyboard focus in a removed input.
// - Opening the panel changes the selected card or resets its revealed face.
use crate::*;
use std::sync::{Mutex, OnceLock};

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
    paused_position: f64,
    paused_replay_started: Option<Instant>,
    original_rate: f64,
    original_repeat: PlaybackMode,
    original_play_mode: clarora_gpui::flashcard_play_mode::FlashcardPlayMode,
    note_cards: usize,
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
            paused_position: 0.,
            paused_replay_started: None,
            original_rate: 1.,
            original_repeat: PlaybackMode::Normal,
            original_play_mode: Default::default(),
            note_cards: 0,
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
        Ok(())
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
            self.started.elapsed() < Duration::from_secs(30),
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
                            .any(|c| c.contains("TextView")),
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
                    || state.paused
                    || state.position < 1.65
                {
                    return Ok(false);
                }
                ensure!(
                    state.position < 2.2 && state.duration > 3.9,
                    "playback fixture did not start inside bounded clip"
                );
                self.replay_revision = state.load_revision;
                Self::keys(window, cx, &["space"]);
            }
            16 => {
                if !self.settled() {
                    return Ok(false);
                }
                let state = app.media.player.snapshot();
                ensure!(
                    state.path == self.replay_path.to_string_lossy() && state.paused,
                    "Space did not pause the active card clip"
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
                if !self.settled() {
                    return Ok(false);
                }
                let state = app.media.player.snapshot();
                ensure!(
                    state.load_revision == self.replay_revision
                        && state.paused
                        && (state.position - self.paused_position).abs() < 0.1,
                    "R restarted or flipped a paused card after the shortcut migration"
                );
                self.same_replay_card(app)?;
                self.replay_note("R no longer replays or flips the flashcard", app);
                Self::keys(window, cx, &["space"]);
            }
            18 => {
                if !self.settled() {
                    return Ok(false);
                }
                let state = app.media.player.snapshot();
                ensure!(
                    !state.paused
                        && state.load_revision == self.replay_revision
                        && state.position > self.paused_position,
                    "Space did not resume the paused card clip"
                );
                self.same_replay_card(app)?;
                self.replay_note("Space resumes the paused card clip", app);
                app.handle(Action::Rate(2.), window, cx);
            }
            19 => {
                let state = app.media.player.snapshot();
                if !state.eof {
                    return Ok(false);
                }
                ensure!(
                    (1.0..=2.35).contains(&state.position)
                        && state.duration > 3.9
                        && state.error.is_empty()
                        && app
                            .current_card()
                            .is_some_and(|card| (card.start - 1.).abs() < 0.0001
                                && (card.end - 2.2).abs() < 0.0001),
                    "played clip overran saved end or used whole file: position={},duration={}",
                    state.position,
                    state.duration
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
                // Card note input must own Space/Enter/digits/arrows while the
                // panel is open, then return those shortcuts after collapse.
                let card = app.current_card().unwrap();
                self.replay_card = card.id.clone();
                self.replay_index = app.index;
                self.replay_revealed = app.revealed;
                self.note_cards = app.cards.len();
                let state = app.media.player.snapshot();
                self.replay_revision = state.load_revision;
                self.paused_position = state.position;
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
                    app.revealed
                        && app
                            .current_card()
                            .is_some_and(|card| card.id == self.replay_card)
                        && app.index == self.replay_index,
                    "Space did not flip after the note panel collapsed"
                );
                self.note("Space flips again after notes close");
                self.report(true, None)?;
                self.stage = 31;
                return Ok(true);
            }
            _ => return Ok(true),
        }
        self.advance();
        Ok(false)
    }
}
