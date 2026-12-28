//! Hidden-window E2E of actual audio actions and libmpv sentence requests.
use crate::*;
use subtitle_text_ui::Surface;

const CENTERING_AUDIO: &str = "centering-audio";
const CENTERING_GROUP: &str = "probe-group-centering";
const CENTERING_CUES: usize = 26;
const CENTERING_START_MS: u64 = 300;
const CENTERING_DURATION_MS: u64 = 1400;
const CENTERING_GAP_MS: u64 = 400;
const CENTERING_PERIOD_MS: u64 = CENTERING_DURATION_MS + CENTERING_GAP_MS;

fn centering_timestamp(ms: u64) -> String {
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1000) % 60,
        ms % 1000
    )
}

fn centering_cue_start_ms(index: usize) -> u64 {
    CENTERING_START_MS + index as u64 * CENTERING_PERIOD_MS
}

pub(crate) fn prepare(out: &Path) -> Result<Library> {
    let lib = ui_controller_probe::prepare(out)?;
    let wav = lib.root.join("media/repeat.wav");
    let mut writer = hound::WavWriter::create(
        &wav,
        hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for i in 0..64000 {
        writer.write_sample(((i as f32 / 10.).sin() * 1000.) as i16)?;
    }
    writer.finalize()?;
    let srt = lib.root.join("media/repeat.srt");
    fs::write(
        &srt,
        "1\n00:00:00,300 --> 00:00:00,800\nAlpha sentence.\n\n2\n00:00:01,200 --> 00:00:01,700\nBeta sentence.\n\n3\n00:00:02,000 --> 00:00:02,500\nGamma sentence.\n",
    )?;
    for id in ["repeat-audio", "repeat-other"] {
        lib.put("listening_audios",json!({"id":id,"practice_id":"probe-group-a","name":id,"audio_uri":wav,"subtitle_uri":srt}))?;
    }
    let selection = lib.root.join("media/selection.srt");
    fs::write(
        &selection,
        "1\n00:00:00,300 --> 00:00:00,800\nWhen is the train leaving?\n火车🌱什么时候出发？\n\n2\n00:00:01,200 --> 00:00:01,700\nWhy did you leave?\n你为什么离开？\n",
    )?;
    lib.put("listening_audios",json!({"id":"selection-audio","practice_id":"probe-group-a","name":"Bilingual selection fixture","audio_uri":wav,"subtitle_uri":selection}))?;
    let centering_wav = lib.root.join("media/centering.wav");
    let mut writer = hound::WavWriter::create(
        &centering_wav,
        hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for i in 0..(16000 * 48) {
        writer.write_sample(((i as f32 / 11.).sin() * 1100.) as i16)?;
    }
    writer.finalize()?;
    let centering_srt = lib.root.join("media/centering.srt");
    let mut srt = String::new();
    for i in 0..CENTERING_CUES {
        let (original, translation) = match i % 3 {
            0 => (format!("Short cue {}.", i + 1), "短句。".to_string()),
            1 => (
                format!(
                    "This deliberately long subtitle sentence number {} keeps wrapping across several lines so its measured row height differs clearly from short cues while the player follows it.",
                    i + 1
                ),
                format!(
                    "第 {} 句特意写得很长，用来验证多行字幕在真实播放中保持居中，即使每句高度不同也不会偏离视口中心。",
                    i + 1
                ),
            ),
            _ => (
                format!("Pure English sentence {} without translation.", i + 1),
                String::new(),
            ),
        };
        let start = centering_cue_start_ms(i);
        let end = start + CENTERING_DURATION_MS;
        srt.push_str(&format!(
            "{}\n{} --> {}\n{}\n",
            i + 1,
            centering_timestamp(start),
            centering_timestamp(end),
            original
        ));
        if !translation.is_empty() {
            srt.push_str(&translation);
            srt.push('\n');
        }
        srt.push('\n');
    }
    fs::write(&centering_srt, srt)?;
    lib.put(
        "listening_practices",
        json!({"id": CENTERING_GROUP, "name": "字幕居中探针"}),
    )?;
    lib.put(
        "listening_audios",
        json!({
            "id": CENTERING_AUDIO,
            "practice_id": CENTERING_GROUP,
            "name": "Variable-height subtitle centering fixture",
            "audio_uri": centering_wav,
            "subtitle_uri": centering_srt,
        }),
    )?;
    if let Some(directory) = std::env::var_os("CLARORA_DICTIONARY_FIXTURE_DIR") {
        let info = clarora_gpui::dictionary::import_directory(Path::new(&directory))?;
        clarora_gpui::dictionary::save_info(&lib, &info)?;
    }
    Ok(lib)
}

struct CenteringFlow {
    entered: bool,
    stage: u8,
    started: Instant,
    stage_started: Instant,
    heights: [Option<f32>; 3],
    expected_selection: String,
}

impl CenteringFlow {
    fn new() -> Self {
        Self {
            entered: false,
            stage: 0,
            started: Instant::now(),
            stage_started: Instant::now(),
            heights: [None; 3],
            expected_selection: String::new(),
        }
    }
    fn next(&mut self) {
        self.stage += 1;
        self.stage_started = Instant::now();
    }
    fn draw(window: &Window, cx: &mut Context<AppView>) {
        let handle = window.window_handle();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| window.draw(cx).clear(cx));
        });
    }
    fn document(app: &AppView) -> clarora_gpui::subtitle_selection::Document {
        clarora_gpui::subtitle_selection::Document::new(
            app.audio.current_id.clone(),
            &app.audio.cues,
        )
    }
    fn selection_range(app: &AppView, cue: usize) -> Result<std::ops::Range<usize>> {
        let doc = Self::document(app);
        let original = doc
            .cues
            .get(cue)
            .context("missing centering cue")?
            .original
            .clone();
        let text = doc
            .text
            .get(original.clone())
            .context("centering cue text range is invalid")?;
        let prefix = "Short cue";
        ensure!(
            text.starts_with(prefix),
            "centering cue {cue} text {text:?} does not start with {prefix:?}"
        );
        Ok(original.start..original.start + prefix.len())
    }
    fn points(
        app: &AppView,
        surface: Surface,
        range: std::ops::Range<usize>,
    ) -> Result<(Point<Pixels>, Point<Pixels>)> {
        let visible = if surface == Surface::Focus {
            app.audio.current_scroll.bounds()
        } else {
            app.audio.scroll.viewport_bounds()
        };
        let state = app.subtitle_text.borrow();
        Ok((
            state
                .probe_point(surface, range.start, visible)
                .with_context(|| {
                    format!(
                        "centering selection start {} not painted on {surface:?}; visible {visible:?}; fragments {:?}",
                        range.start,
                        state.probe_fragments(surface)
                    )
                })?,
            state
                .probe_point(surface, range.end, visible)
                .with_context(|| {
                    format!(
                        "centering selection end {} not painted on {surface:?}; visible {visible:?}",
                        range.end
                    )
                })?,
        ))
    }
    fn drag(
        app: &AppView,
        surface: Surface,
        cue: usize,
        window: &Window,
        cx: &mut Context<AppView>,
    ) -> Result<String> {
        let range = Self::selection_range(app, cue)?;
        let expected = Self::document(app)
            .text
            .get(range.clone())
            .context("centering selection range is invalid")?
            .to_string();
        let (start, end) = Self::points(app, surface, range)?;
        native_probe_input::send(
            window,
            cx,
            vec![
                native_probe_input::MouseEvent::Down(start),
                native_probe_input::MouseEvent::Drag(end),
                native_probe_input::MouseEvent::Up(end),
            ],
        )?;
        Ok(expected)
    }
    fn center_error(app: &AppView, active: usize) -> Option<f32> {
        let viewport = app.audio.scroll.viewport_bounds();
        let item = app.audio.scroll.bounds_for_item(active)?;
        Some((f32::from(item.center().y) - f32::from(viewport.center().y)).abs())
    }
    fn off_center(app: &AppView, active: usize) -> bool {
        Self::center_error(app, active).is_none_or(|error| error > 20.0)
    }
    fn wait_centered(
        &self,
        app: &AppView,
        active: usize,
        window: &Window,
        cx: &mut Context<AppView>,
        label: &str,
    ) -> Result<bool> {
        if Self::center_error(app, active).is_some_and(|error| error <= 2.0) {
            return Ok(true);
        }
        ensure!(
            self.stage_started.elapsed() < Duration::from_secs(5),
            "{label}: active {:?} is not centered: error={:?} viewport={:?} item={:?} selection={}",
            app.audio.active,
            Self::center_error(app, active),
            app.audio.scroll.viewport_bounds(),
            app.audio.scroll.bounds_for_item(active),
            app.has_subtitle_selection()
        );
        Self::draw(window, cx);
        Ok(false)
    }
    fn wait_selection(
        &self,
        app: &AppView,
        surface: Surface,
        cue: usize,
        window: &Window,
        cx: &mut Context<AppView>,
        label: &str,
    ) -> Result<bool> {
        let selected = app.has_subtitle_selection();
        let text = app.subtitle_text.borrow().selection_text();
        let paused = app.media.snapshot.paused;
        let offer = app.assistant.offer.is_some();
        let focus_cue = app.selected_focus_cue();
        let surface_ok = if surface == Surface::Focus {
            focus_cue == Some(cue)
        } else {
            focus_cue.is_none()
        };
        if selected && text == self.expected_selection && paused && offer && surface_ok {
            return Ok(true);
        }
        ensure!(
            self.stage_started.elapsed() < Duration::from_secs(3),
            "{label}: selection not ready: selected={selected} text={text:?} expected={:?} paused={paused} offer={offer} focus_cue={focus_cue:?}",
            self.expected_selection
        );
        Self::draw(window, cx);
        Ok(false)
    }
    fn drag_if_painted(
        &mut self,
        app: &AppView,
        surface: Surface,
        cue: usize,
        window: &Window,
        cx: &mut Context<AppView>,
        label: &str,
    ) -> Result<bool> {
        let range = Self::selection_range(app, cue)?;
        if Self::points(app, surface, range.clone()).is_err() {
            ensure!(
                self.stage_started.elapsed() < Duration::from_secs(4),
                "{label}: cue {cue} text was not painted on {surface:?}: fragments={:?}",
                app.subtitle_text.borrow().probe_fragments(surface)
            );
            Self::draw(window, cx);
            return Ok(false);
        }
        self.expected_selection = Self::drag(app, surface, cue, window, cx)?;
        Ok(true)
    }
    fn seek_paused(
        &self,
        app: &mut AppView,
        cue: usize,
        window: &Window,
        cx: &mut Context<AppView>,
    ) {
        app.media.player.set("pause", "yes");
        app.media.player.command([
            "seek".into(),
            Self::cue_seek_time(cue).to_string(),
            "absolute+exact".into(),
        ]);
        Self::draw(window, cx);
    }
    fn cue_seek_time(cue: usize) -> f64 {
        centering_cue_start_ms(cue) as f64 / 1000. + 0.1
    }
    fn step(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
        cases: &mut Vec<Value>,
        observations: &mut Vec<Value>,
    ) -> Result<bool> {
        if !self.entered {
            self.entered = true;
            self.started = Instant::now();
            self.stage_started = Instant::now();
        }
        ensure!(
            self.started.elapsed() < Duration::from_secs(60),
            "audio centering flow timeout at stage {}: active={:?} position={} paused={} selection={} status={}",
            self.stage,
            app.audio.active,
            app.media.snapshot.position,
            app.media.snapshot.paused,
            app.has_subtitle_selection(),
            app.status
        );
        ensure!(
            self.stage_started.elapsed() < Duration::from_secs(8),
            "audio centering stage {} timed out: active={:?} position={} paused={} follow={} selection={} status={}",
            self.stage,
            app.audio.active,
            app.media.snapshot.position,
            app.media.snapshot.paused,
            app.audio.follow,
            app.has_subtitle_selection(),
            app.status
        );
        let state = app.media.snapshot.clone();
        match self.stage {
            0 => {
                if app.page != "listening" {
                    app.handle(Action::Page("listening".into()), window, cx);
                }
                if app.audio.blind.enabled {
                    app.handle(Action::AudioBlind(false), window, cx);
                }
                if app.audio.clip_mode {
                    app.handle(Action::AudioClipMode, window, cx);
                }
                if app.assistant_open {
                    app.handle(Action::Assistant, window, cx);
                }
                app.handle(Action::Audio(CENTERING_AUDIO.into()), window, cx);
            }
            1 => {
                if app.audio.current_id != CENTERING_AUDIO
                    || app.loads.restore_pending
                    || app.audio.cues.len() != CENTERING_CUES
                    || !app.media.session.is_audio(CENTERING_AUDIO)
                    || app.media.snapshot.duration <= 0.
                {
                    return Ok(false);
                }
                if app.audio.repeat_mode != PlaybackMode::Normal {
                    app.handle(Action::AudioRepeat(0), window, cx);
                }
                if !app.audio.show_current {
                    app.handle(Action::AudioCurrent, window, cx);
                }
                if !app.audio.follow {
                    app.handle(Action::AudioFollow, window, cx);
                }
                app.subtitle_text.borrow_mut().clear();
                app.assistant.offer = None;
                app.media.player.set("pause", "yes");
                app.media.player.command([
                    "seek".into(),
                    Self::cue_seek_time(3).to_string(),
                    "absolute+exact".into(),
                ]);
                Self::draw(window, cx);
            }
            2 => {
                if !state.paused
                    || (state.position - Self::cue_seek_time(3)).abs() > 0.12
                    || app.audio.active != Some(3)
                {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                if !self.wait_centered(app, 3, window, cx, "normal playback start")? {
                    return Ok(false);
                }
                observations.push(json!({
                    "event": "audio centering normal playback start",
                    "position": state.position, "active": app.audio.active,
                    "viewport": format!("{:?}", app.audio.scroll.viewport_bounds()),
                    "item": format!("{:?}", app.audio.scroll.bounds_for_item(3)),
                }));
                app.handle(Action::Play, window, cx);
            }
            3 => {
                if state.paused || app.audio.active != Some(3) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                if !self.wait_centered(app, 3, window, cx, "short cue during playback")? {
                    return Ok(false);
                }
                self.heights[0] = app
                    .audio
                    .scroll
                    .bounds_for_item(3)
                    .map(|bounds| f32::from(bounds.size.height));
                observations.push(json!({
                    "event": "audio centering cue 3",
                    "active": app.audio.active, "position": state.position,
                    "height": self.heights[0], "error": Self::center_error(app, 3),
                }));
            }
            4 => {
                if state.paused || app.audio.active != Some(4) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                if !self.wait_centered(
                    app,
                    4,
                    window,
                    cx,
                    "long wrapped cue after inter-cue gap",
                )? {
                    return Ok(false);
                }
                self.heights[1] = app
                    .audio
                    .scroll
                    .bounds_for_item(4)
                    .map(|bounds| f32::from(bounds.size.height));
                observations.push(json!({
                    "event": "audio centering cue 4",
                    "active": app.audio.active, "position": state.position,
                    "height": self.heights[1], "error": Self::center_error(app, 4),
                }));
            }
            5 => {
                if state.paused || app.audio.active != Some(5) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                if !self.wait_centered(
                    app,
                    5,
                    window,
                    cx,
                    "pure English cue after inter-cue gap",
                )? {
                    return Ok(false);
                }
                self.heights[2] = app
                    .audio
                    .scroll
                    .bounds_for_item(5)
                    .map(|bounds| f32::from(bounds.size.height));
                let [Some(short), Some(long), Some(pure)] = self.heights else {
                    anyhow::bail!(
                        "centering fixture heights were not painted: {:?}",
                        self.heights
                    );
                };
                ensure!(
                    long > short && short > pure,
                    "centering fixture did not produce distinct row heights: short={short} long={long} pure={pure}"
                );
                observations.push(json!({
                    "event": "audio centering cue 5",
                    "active": app.audio.active, "position": state.position,
                    "height": self.heights[2], "error": Self::center_error(app, 5),
                    "heights": self.heights,
                }));
                cases.push(json!({
                    "case": "variable-height audio subtitles stay centered during normal playback and gaps",
                    "passed": true,
                }));
            }
            6 => {
                ensure!(
                    app.audio.active == Some(5) && !state.paused,
                    "manual scroll fixture missed active cue 5: active={:?} paused={}",
                    app.audio.active,
                    state.paused
                );
                let viewport = app.audio.scroll.viewport_bounds();
                ensure!(
                    viewport.size.width > px(0.) && viewport.size.height > px(0.),
                    "audio transcript viewport was not painted before wheel scroll: {viewport:?}"
                );
                // Dispatch a real pointer/trackpad scroll event rather than
                // calling `scroll_to`, so any `set_scroll_handler` regression
                // that permanently disables `audio.follow` is caught here.
                let position = point(
                    viewport.left() + viewport.size.width * 0.5,
                    viewport.top() + viewport.size.height * 0.5,
                );
                window.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position,
                        delta: ScrollDelta::Pixels(point(px(0.), px(-480.))),
                        modifiers: Modifiers::default(),
                        touch_phase: TouchPhase::Moved,
                        source: ScrollSource::Pointer,
                    }),
                    cx,
                );
                Self::draw(window, cx);
            }
            7 => {
                ensure!(
                    app.audio.active == Some(5) && !state.paused,
                    "playback advanced before manual scroll offset was observed: active={:?} paused={}",
                    app.audio.active,
                    state.paused
                );
                ensure!(
                    app.audio.follow,
                    "real wheel scroll on audio transcript unexpectedly disabled audio.follow"
                );
                if !Self::off_center(app, 5) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                observations.push(json!({
                    "event": "audio centering real wheel scroll",
                    "active": app.audio.active, "position": state.position,
                    "follow": app.audio.follow,
                    "error": Self::center_error(app, 5),
                }));
            }
            8 => {
                if state.paused || app.audio.active != Some(6) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                if !self.wait_centered(app, 6, window, cx, "next cue after manual scroll")? {
                    return Ok(false);
                }
                observations.push(json!({
                    "event": "audio centering after manual scroll",
                    "active": app.audio.active, "position": state.position,
                    "error": Self::center_error(app, 6),
                }));
                cases.push(json!({
                    "case": "manual audio subtitle scroll recenters on next active cue",
                    "passed": true,
                }));
            }
            9 => {
                self.seek_paused(app, 6, window, cx);
            }
            10 => {
                if !state.paused
                    || (state.position - Self::cue_seek_time(6)).abs() > 0.12
                    || app.audio.active != Some(6)
                {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                if !self.drag_if_painted(
                    app,
                    Surface::Audio,
                    6,
                    window,
                    cx,
                    "audio transcript selection",
                )? {
                    return Ok(false);
                }
            }
            11 => {
                if !self.wait_selection(
                    app,
                    Surface::Audio,
                    6,
                    window,
                    cx,
                    "audio transcript selection",
                )? {
                    return Ok(false);
                }
                app.audio.scroll.scroll_to(ListOffset {
                    item_ix: 14,
                    offset_in_item: px(0.),
                });
                Self::draw(window, cx);
            }
            12 => {
                if !app.has_subtitle_selection() || !Self::off_center(app, 6) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                observations.push(json!({
                    "event": "audio transcript selection before play",
                    "selected": app.subtitle_text.borrow().selection_text(),
                    "offer": app.assistant.offer.is_some(),
                    "paused": state.paused, "position": state.position,
                    "error": Self::center_error(app, 6),
                }));
                app.handle(Action::Play, window, cx);
                ensure!(
                    !app.has_subtitle_selection() && app.assistant.offer.is_none(),
                    "Action::Play did not clear the audio transcript selection and offer"
                );
            }
            13 => {
                if state.paused || app.audio.active != Some(6) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                if !self.wait_centered(app, 6, window, cx, "selection play current cue")? {
                    return Ok(false);
                }
                observations.push(json!({
                    "event": "audio transcript selection after play",
                    "active": app.audio.active, "position": state.position,
                    "error": Self::center_error(app, 6),
                    "selection": app.has_subtitle_selection(),
                    "offer": app.assistant.offer.is_some(),
                }));
            }
            14 => {
                if state.paused || app.audio.active != Some(7) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                if !self.wait_centered(app, 7, window, cx, "selection play next cue")? {
                    return Ok(false);
                }
                ensure!(
                    !app.has_subtitle_selection()
                        && app.assistant.offer.is_none()
                        && app.selected_focus_cue().is_none(),
                    "audio transcript selection play left selection or focus lock"
                );
                observations.push(json!({
                    "event": "audio transcript selection play advanced",
                    "active": app.audio.active, "position": state.position,
                    "error": Self::center_error(app, 7),
                }));
                cases.push(json!({
                    "case": "audio transcript selection play clears selection and restores centering",
                    "passed": true,
                }));
            }
            15 => {
                if !app.audio.show_current {
                    app.handle(Action::AudioCurrent, window, cx);
                }
                self.seek_paused(app, 9, window, cx);
            }
            16 => {
                if !state.paused
                    || (state.position - Self::cue_seek_time(9)).abs() > 0.12
                    || app.audio.active != Some(9)
                {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                if !self.drag_if_painted(
                    app,
                    Surface::Focus,
                    9,
                    window,
                    cx,
                    "current sentence card selection",
                )? {
                    return Ok(false);
                }
            }
            17 => {
                if !self.wait_selection(
                    app,
                    Surface::Focus,
                    9,
                    window,
                    cx,
                    "current sentence card selection",
                )? {
                    return Ok(false);
                }
                app.audio.scroll.scroll_to(ListOffset {
                    item_ix: 16,
                    offset_in_item: px(0.),
                });
                Self::draw(window, cx);
            }
            18 => {
                if !app.has_subtitle_selection()
                    || app.selected_focus_cue() != Some(9)
                    || !Self::off_center(app, 9)
                {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                observations.push(json!({
                    "event": "current sentence card selection before play",
                    "selected": app.subtitle_text.borrow().selection_text(),
                    "offer": app.assistant.offer.is_some(),
                    "focus_cue": app.selected_focus_cue(),
                    "paused": state.paused, "position": state.position,
                    "error": Self::center_error(app, 9),
                }));
                app.handle(Action::Play, window, cx);
                ensure!(
                    !app.has_subtitle_selection()
                        && app.assistant.offer.is_none()
                        && app.selected_focus_cue().is_none(),
                    "Action::Play did not clear the current card selection lock"
                );
            }
            19 => {
                if state.paused || app.audio.active != Some(9) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                if !self.wait_centered(app, 9, window, cx, "focus selection play current cue")? {
                    return Ok(false);
                }
                observations.push(json!({
                    "event": "current sentence card selection after play",
                    "active": app.audio.active, "position": state.position,
                    "error": Self::center_error(app, 9),
                    "focus_cue": app.selected_focus_cue(),
                    "selection": app.has_subtitle_selection(),
                }));
            }
            20 => {
                if state.paused || app.audio.active != Some(10) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                if !self.wait_centered(app, 10, window, cx, "focus selection play next cue")? {
                    return Ok(false);
                }
                ensure!(
                    !app.has_subtitle_selection()
                        && app.assistant.offer.is_none()
                        && app.selected_focus_cue().is_none(),
                    "current sentence card selection play kept the card locked"
                );
                observations.push(json!({
                    "event": "current sentence card selection play advanced",
                    "active": app.audio.active, "position": state.position,
                    "error": Self::center_error(app, 10),
                }));
                cases.push(json!({
                    "case": "audio current sentence selection play clears card lock and keeps centering",
                    "passed": true,
                }));
            }
            21 => {
                self.seek_paused(app, 12, window, cx);
            }
            22 => {
                if !state.paused
                    || (state.position - Self::cue_seek_time(12)).abs() > 0.12
                    || app.audio.active != Some(12)
                {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                if !self.wait_centered(app, 12, window, cx, "follow toggle baseline")? {
                    return Ok(false);
                }
                if app.audio.follow {
                    app.handle(Action::AudioFollow, window, cx);
                }
                ensure!(!app.audio.follow, "audio follow did not turn off");
                Self::draw(window, cx);
            }
            23 => {
                if !self.drag_if_painted(
                    app,
                    Surface::Audio,
                    12,
                    window,
                    cx,
                    "follow toggle selection",
                )? {
                    return Ok(false);
                }
            }
            24 => {
                if !self.wait_selection(
                    app,
                    Surface::Audio,
                    12,
                    window,
                    cx,
                    "follow toggle selection",
                )? {
                    return Ok(false);
                }
                ensure!(
                    !app.audio.follow,
                    "follow unexpectedly turned on during selection"
                );
                app.audio.scroll.scroll_to(ListOffset {
                    item_ix: 20,
                    offset_in_item: px(0.),
                });
                Self::draw(window, cx);
            }
            25 => {
                if !app.has_subtitle_selection() || app.audio.follow || !Self::off_center(app, 12) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                observations.push(json!({
                    "event": "audio follow off with scroll and selection",
                    "selected": app.subtitle_text.borrow().selection_text(),
                    "offer": app.assistant.offer.is_some(),
                    "follow": app.audio.follow,
                    "error": Self::center_error(app, 12),
                }));
                app.handle(Action::AudioFollow, window, cx);
                ensure!(
                    app.audio.follow
                        && !app.has_subtitle_selection()
                        && app.assistant.offer.is_none(),
                    "turning audio follow on did not clear blocking selection or offer"
                );
            }
            26 => {
                if app.audio.active != Some(12) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                if !self.wait_centered(app, 12, window, cx, "follow toggle recenter")? {
                    return Ok(false);
                }
                // Regression guard: active English cue must remain enlarged
                // (focused == active) both while following and when follow is
                // toggled off without an active text selection.
                ensure!(
                    app.audio.center.focused(app.audio.active, true) == Some(12),
                    "active cue 12 lost focus/enlargement after follow recenter"
                );
                observations.push(json!({
                    "event": "audio follow toggle recentered",
                    "active": app.audio.active, "position": state.position,
                    "error": Self::center_error(app, 12),
                    "follow": app.audio.follow,
                }));
                cases.push(json!({
                    "case": "toggling audio follow off scroll and on recenters and clears selection",
                    "passed": true,
                }));
            }
            27 => {
                if !self.drag_if_painted(
                    app,
                    Surface::Audio,
                    12,
                    window,
                    cx,
                    "escape clear selection",
                )? {
                    return Ok(false);
                }
            }
            28 => {
                if !self.wait_selection(
                    app,
                    Surface::Audio,
                    12,
                    window,
                    cx,
                    "escape clear selection",
                )? {
                    return Ok(false);
                }
                app.audio.scroll.scroll_to(ListOffset {
                    item_ix: 20,
                    offset_in_item: px(0.),
                });
                Self::draw(window, cx);
            }
            29 => {
                if !app.has_subtitle_selection() || !Self::off_center(app, 12) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                observations.push(json!({
                    "event": "escape clear selection before key",
                    "selected": app.subtitle_text.borrow().selection_text(),
                    "paused": state.paused, "error": Self::center_error(app, 12),
                }));
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx);
                    });
                });
            }
            30 => {
                if app.has_subtitle_selection() {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                if !self.wait_centered(app, 12, window, cx, "escape clear recenter")? {
                    return Ok(false);
                }
                observations.push(json!({
                    "event": "escape clear selection recentered",
                    "active": app.audio.active, "position": state.position,
                    "error": Self::center_error(app, 12),
                    "selection": app.has_subtitle_selection(),
                }));
                cases.push(json!({
                    "case": "escape clearing audio subtitle selection recenters current cue",
                    "passed": true,
                }));
                return Ok(true);
            }
            _ => return Ok(true),
        }
        self.next();
        Ok(false)
    }
}

pub(crate) struct Probe {
    out: PathBuf,
    started: Instant,
    stage: usize,
    cases: Vec<Value>,
    request: u64,
    plays: u32,
    infinite_seek: bool,
    finite_resume: bool,
    observations: Vec<Value>,
    current_card_stage: u8,
    shortcut_stage: u8,
    current_card_click: Option<Instant>,
    transcript_top: Pixels,
    eof_stage: u8,
    eof_guard_stage: u8,
    eof_observation: Value,
    eof_clicked_at: Option<Instant>,
    eof_paused_at: f64,
    eof_load_revision: u64,
    eof_restore_revision: u64,
    eof_path: String,
    assistant_selection: assistant_selection_probe::Probe,
    audio_selection: audio_selection_probe::Flow,
    normal_seek_stage: u8,
    normal_seek_before: f64,
    centering: CenteringFlow,
}
impl Probe {
    pub(crate) fn new(out: &Path) -> Self {
        Self {
            out: out.into(),
            started: Instant::now(),
            stage: 0,
            cases: vec![],
            request: 0,
            plays: 1,
            infinite_seek: false,
            finite_resume: false,
            observations: vec![],
            current_card_stage: 0,
            shortcut_stage: 0,
            current_card_click: None,
            transcript_top: px(0.),
            eof_stage: 0,
            eof_guard_stage: 0,
            eof_observation: Value::Null,
            eof_clicked_at: None,
            eof_paused_at: 0.,
            eof_load_revision: 0,
            eof_restore_revision: 0,
            eof_path: String::new(),
            assistant_selection: assistant_selection_probe::Probe::new(),
            audio_selection: audio_selection_probe::Flow::new(),
            normal_seek_stage: 0,
            normal_seek_before: 0.,
            centering: CenteringFlow::new(),
        }
    }
    fn note(&mut self, name: &str, app: &AppView) {
        self.cases.push(json!({"case":name,"passed":true,"mode":app.audio.repeat_mode.index(),"cue":app.media.session.audio_sentence().map(|s|s.index),"playback":app.media.snapshot.sentence_repeat.as_ref().map(|r|json!({"request":r.request_id,"current":r.current_play,"total":r.total_plays,"finished":r.finished}))}));
    }
    fn report(&self, passed: bool, error: Option<String>) -> Result<()> {
        fs::write(
            self.out.join("audio-repeat-report.json"),
            serde_json::to_vec_pretty(
                &json!({"passed":passed,"stage":self.stage,"error":error,"cases":self.cases,"observations":self.observations,"real_libmpv":true,"hidden_native_window":true,"physical_input_verified":false,"native_pointer_events":true,"eof_stage":self.eof_stage}),
            )?,
        )?;
        Ok(())
    }
    fn draw(window: &Window, cx: &mut Context<AppView>) {
        let handle = window.window_handle();
        cx.defer(move |cx| {
            // Failure cleanup can remove the window before this deferred draw.
            let _ = handle.update(cx, |_, window, cx| window.draw(cx).clear(cx));
        });
    }
    fn click_audio_play(
        &mut self,
        event: &str,
        app: &AppView,
        window: &Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        let bounds = app.audio.waveform_bounds.get();
        ensure!(
            bounds.size.width > px(300.) && bounds.size.height == px(48.),
            "audio play button has no rendered waveform anchor: {bounds:?}"
        );
        // Play shares the horizontal center of the waveform.
        // below the waveform: 4px gap, 20px timeline, 4px gap, play center.
        let position = point(bounds.center().x, bounds.bottom() + px(48.));
        ensure!(
            position.y < window.viewport_size().height,
            "audio play button is outside the native viewport"
        );
        ensure!(
            bounds.bottom() + px(80.) <= window.viewport_size().height,
            "audio footer controls are outside the native viewport"
        );
        let state = app.media.player.snapshot();
        self.observations.push(json!({
            "event": event, "eof_stage": self.eof_stage,
            "control": "audio-play", "action": "Action::Play",
            "input": "AppKit mouseDown/mouseUp on the rendered audio footer",
            "click": [f32::from(position.x), f32::from(position.y)],
            "waveform_bounds": [f32::from(bounds.left()), f32::from(bounds.top()),
                f32::from(bounds.right()), f32::from(bounds.bottom())],
            "position": state.position, "duration": state.duration,
            "paused": state.paused, "eof": state.eof,
            "path": state.path, "load_revision": state.load_revision,
            "current_id": app.audio.current_id, "mode": app.audio.repeat_mode.index(),
        }));
        Self::draw(window, cx);
        native_probe_input::send(
            window,
            cx,
            vec![
                native_probe_input::MouseEvent::Down(position),
                native_probe_input::MouseEvent::Up(position),
            ],
        )?;
        self.eof_clicked_at = Some(Instant::now());
        Ok(())
    }
    fn eof_click_pending(&self, seconds: u64, message: &str) -> Result<()> {
        ensure!(
            self.eof_clicked_at
                .is_some_and(|at| at.elapsed() < Duration::from_secs(seconds)),
            "{message}"
        );
        Ok(())
    }
    fn eof_fixture_ready(app: &AppView) -> bool {
        app.audio.current_id == "repeat-audio"
            && app.audio.cues.iter().map(|cue| cue.text.as_str()).eq([
                "Alpha sentence.",
                "Beta sentence.",
                "Gamma sentence.",
            ])
    }
    fn eof_invalid_material_step(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        match self.eof_guard_stage {
            0 => {
                // Select a row whose URI differs while the old track remains at EOF.
                app.audio.current_id = "probe-audio-a".into();
                Self::draw(window, cx);
            }
            1 => self.click_audio_play(
                "native play rejects mismatched selected audio at EOF",
                app,
                window,
                cx,
            )?,
            2 | 3 => {
                if self
                    .eof_clicked_at
                    .is_some_and(|at| at.elapsed() < Duration::from_millis(200))
                {
                    return Ok(false);
                }
                let state = app.media.player.snapshot();
                ensure!(
                    state.paused
                        && state.eof
                        && state.position >= state.duration - 0.25
                        && state.path == self.eof_path
                        && state.load_revision == self.eof_load_revision,
                    "EOF play with invalid audio material changed the loaded track"
                );
                if self.eof_guard_stage == 2 {
                    self.note("native audio play at EOF rejects mismatched material", app);
                    app.audio.current_id.clear();
                    self.observations.push(json!({
                        "event": "Action::Play with empty audio context at real EOF",
                        "input": "actual AppView action; empty-material UI button is disabled",
                        "position": state.position, "paused": state.paused, "eof": state.eof,
                        "path": state.path, "load_revision": state.load_revision,
                    }));
                    app.handle(Action::Play, window, cx);
                    self.eof_clicked_at = Some(Instant::now());
                } else {
                    self.note("audio play at EOF rejects an empty material context", app);
                    self.eof_restore_revision = app.data.revision;
                    app.audio.current_id = "repeat-audio".into();
                    app.refresh();
                    self.eof_clicked_at = Some(Instant::now());
                }
                Self::draw(window, cx);
            }
            4 => {
                if !Self::eof_fixture_ready(app) || app.data.revision == self.eof_restore_revision {
                    self.eof_click_pending(
                        2,
                        "EOF material guard did not restore original subtitle fixture",
                    )?;
                    return Ok(false);
                }
                self.observations.push(json!({
                    "event": "original EOF fixture metadata restored without reloading media",
                    "current_id": app.audio.current_id,
                    "previous_data_revision": self.eof_restore_revision,
                    "accepted_data_revision": app.data.revision,
                    "cues": app.audio.cues,
                    "path": app.media.player.snapshot().path,
                    "load_revision": app.media.player.snapshot().load_revision,
                }));
                self.note(
                    "audio EOF invalid-context checks restore original subtitle fixture",
                    app,
                );
            }
            _ => return Ok(true),
        }
        self.eof_guard_stage += 1;
        Ok(false)
    }
    fn eof_replay_step(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        if self.eof_stage >= 11 {
            return Ok(true);
        }
        let state = app.media.player.snapshot();
        let mouse = window.mouse_position();
        let observation = json!({
            "flow": "natural EOF and native audio play button", "eof_stage": self.eof_stage,
            "eof_guard_stage": self.eof_guard_stage,
            "position": state.position, "duration": state.duration,
            "paused": state.paused, "eof": state.eof, "path": state.path,
            "load_revision": state.load_revision, "mode": app.audio.repeat_mode.index(),
            "current_id": app.audio.current_id, "error": state.error,
            "mouse": [f32::from(mouse.x), f32::from(mouse.y)],
        });
        // Keep dedicated EOF samples even when the older general log reaches its cap.
        if self.eof_observation != observation {
            self.eof_observation = observation.clone();
            self.observations.push(observation);
        }
        ensure!(
            state.error.is_empty(),
            "EOF replay decoder error: {}",
            state.error
        );
        if self.eof_stage > 0 && self.eof_stage < 11 {
            ensure!(
                (app.audio.current_id == "repeat-audio"
                    || (self.eof_stage == 6 && (1..=3).contains(&self.eof_guard_stage)))
                    && app.audio.repeat_mode == PlaybackMode::Normal
                    && app.media.session.audio_sentence().is_none()
                    && state.path == self.eof_path
                    && state.load_revision == self.eof_load_revision,
                "native audio play changed material, repeat mode or loaded file"
            );
        }
        match self.eof_stage {
            0 => {
                ensure!(
                    state.paused && state.position < 0.1 && !state.eof,
                    "EOF replay must begin paused at the real media start"
                );
                ensure!(
                    (state.duration - 4.).abs() < 0.1,
                    "expected four-second WAV"
                );
                self.eof_load_revision = state.load_revision;
                self.eof_path = state.path;
                Self::draw(window, cx);
            }
            1 => self.click_audio_play("native play from start", app, window, cx)?,
            2 => {
                if state.paused || state.position < 0.65 {
                    self.eof_click_pending(2, "native audio play button did not start playback")?;
                    return Ok(false);
                }
                self.note("native audio play button starts ordinary playback", app);
                self.click_audio_play("native pause before EOF", app, window, cx)?;
            }
            3 => {
                if !state.paused {
                    self.eof_click_pending(2, "native audio pause button did not pause playback")?;
                    return Ok(false);
                }
                ensure!(
                    state.position >= 0.6 && !state.eof,
                    "native pause was not observed before EOF"
                );
                self.eof_paused_at = state.position;
                self.note(
                    "native audio pause button preserves a nonzero position",
                    app,
                );
                Self::draw(window, cx);
            }
            4 => self.click_audio_play("native resume before EOF", app, window, cx)?,
            5 => {
                ensure!(
                    state.position >= self.eof_paused_at - 0.05,
                    "ordinary paused playback incorrectly restarted at zero"
                );
                if state.paused || state.position < self.eof_paused_at + 0.2 {
                    self.eof_click_pending(
                        2,
                        "native audio play button did not resume at paused position",
                    )?;
                    return Ok(false);
                }
                self.note(
                    "native audio play resumes before EOF without rewinding",
                    app,
                );
            }
            6 | 8 => {
                if self.eof_stage == 8 || self.eof_guard_stage == 0 {
                    if !state.eof || !state.paused {
                        self.eof_click_pending(8, "ordinary audio did not reach natural EOF")?;
                        return Ok(false);
                    }
                    ensure!(
                        state.position >= state.duration - 0.25,
                        "natural EOF did not retain the end position: position={} duration={} paused={} eof={}",
                        state.position,
                        state.duration,
                        state.paused,
                        state.eof
                    );
                    self.note(
                        if self.eof_stage == 6 {
                            "ordinary audio reaches natural EOF before replay click"
                        } else {
                            "ordinary audio reaches natural EOF again after replay"
                        },
                        app,
                    );
                }
                if self.eof_stage == 6 && !self.eof_invalid_material_step(app, window, cx)? {
                    return Ok(false);
                }
                self.click_audio_play(
                    if self.eof_stage == 6 {
                        "native play after first natural EOF"
                    } else {
                        "native play after second natural EOF"
                    },
                    app,
                    window,
                    cx,
                )?;
            }
            7 | 9 => {
                if state.paused || state.eof || state.position < 0.2 || state.position > 1.5 {
                    self.eof_click_pending(
                        2,
                        "native audio play button did not rewind and resume after natural EOF",
                    )?;
                    return Ok(false);
                }
                self.note(
                    if self.eof_stage == 7 {
                        "native audio play button rewinds and resumes after natural EOF"
                    } else {
                        "native audio play button replays a second natural EOF"
                    },
                    app,
                );
                if self.eof_stage == 9 {
                    app.media.player.set("pause", "yes");
                    app.media.player.command(["seek", "0", "absolute+exact"]);
                }
            }
            10 => {
                if !state.paused || state.position > 0.1 || state.eof {
                    return Ok(false);
                }
                ensure!(
                    Self::eof_fixture_ready(app),
                    "EOF replay did not preserve the restored three-sentence fixture"
                );
            }
            _ => return Ok(true),
        }
        self.eof_stage += 1;
        Ok(false)
    }
    fn click_current_close(
        app: &AppView,
        window: &Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        let bounds = app.audio.current_scroll.bounds();
        ensure!(
            bounds.size.width > px(100.) && bounds.size.height > px(50.),
            "current sentence card has no rendered bounds"
        );
        let position = point(bounds.right() - px(32.), bounds.top() - px(16.));
        native_probe_input::send(
            window,
            cx,
            vec![
                native_probe_input::MouseEvent::Down(position),
                native_probe_input::MouseEvent::Up(position),
            ],
        )
    }
    fn current_card_step(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        match self.current_card_stage {
            0 => {
                if !app.media.snapshot.paused || app.media.snapshot.position > 0.1 {
                    return Ok(false);
                }
                if !app.audio.show_current {
                    app.handle(Action::AudioCurrent, window, cx);
                }
                ensure!(
                    app.audio.show_current,
                    "current sentence card could not be enabled"
                );
                Self::draw(window, cx);
            }
            1 => {
                ensure!(app.audio.active.is_none(), "expected waiting sentence card");
                self.transcript_top = app.audio.scroll.viewport_bounds().top();
                ensure!(self.transcript_top > px(0.), "subtitle list not rendered");
                let bounds = app.audio.current_scroll.bounds();
                self.observations.push(json!({
                    "current_card_body": [
                        f32::from(bounds.left()),
                        f32::from(bounds.top()),
                        f32::from(bounds.right()),
                        f32::from(bounds.bottom())
                    ],
                    "click": [
                        f32::from(bounds.right() - px(32.)),
                        f32::from(bounds.top() - px(16.))
                    ],
                    "transcript_top": f32::from(self.transcript_top)
                }));
                Self::click_current_close(app, window, cx)?;
                self.current_card_click = Some(Instant::now());
            }
            2 => {
                if app.audio.show_current {
                    if self
                        .current_card_click
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(2))
                    {
                        let mouse = window.mouse_position();
                        self.observations.push(json!({
                            "mouse_after_click": [f32::from(mouse.x), f32::from(mouse.y)],
                            "card_visible": app.audio.show_current
                        }));
                        anyhow::bail!(
                            "clicking the waiting sentence close button did not hide the card"
                        );
                    }
                    return Ok(false);
                }
                Self::draw(window, cx);
            }
            3 => {
                ensure!(
                    !app.audio.show_current,
                    "clicking the waiting sentence close button did not hide the card"
                );
                ensure!(
                    app.audio.scroll.viewport_bounds().top() + px(100.) < self.transcript_top,
                    "hidden sentence card still occupies space"
                );
                ensure!(
                    app.audio.current_id == "repeat-audio"
                        && app.audio.cues.len() == 3
                        && app.media.snapshot.paused
                        && app.audio.repeat_mode == PlaybackMode::Normal,
                    "closing the sentence card changed audio playback or subtitles"
                );
                self.note(
                    "close waiting sentence card and reclaim subtitle space",
                    app,
                );
                app.handle(Action::AudioCurrent, window, cx);
                Self::draw(window, cx);
            }
            4 => {
                ensure!(
                    app.audio.show_current
                        && app.audio.scroll.viewport_bounds().top() > self.transcript_top - px(2.),
                    "subtitle options could not reopen the sentence card"
                );
                self.note("existing current sentence action reopens the card", app);
                app.media.player.command(["seek", "0.5", "absolute+exact"]);
            }
            5 => {
                if (app.media.snapshot.position - 0.5).abs() > 0.04 || app.audio.active != Some(0) {
                    return Ok(false);
                }
                Self::draw(window, cx);
            }
            6 => {
                Self::click_current_close(app, window, cx)?;
                self.current_card_click = Some(Instant::now());
            }
            7 => {
                if app.audio.show_current {
                    ensure!(
                        self.current_card_click
                            .is_some_and(|t| t.elapsed() < Duration::from_secs(2)),
                        "clicking the active sentence close button did not hide the card"
                    );
                    return Ok(false);
                }
                ensure!(
                    !app.audio.show_current
                        && app.media.snapshot.paused
                        && (app.media.snapshot.position - 0.5).abs() < 0.04
                        && app.audio.current_id == "repeat-audio"
                        && app.audio.cues.len() == 3,
                    "closing the active sentence card changed playback or failed to hide"
                );
                self.note("close active sentence card without moving playback", app);
                app.handle(Action::AudioCurrent, window, cx);
                app.media.player.command(["seek", "0", "absolute+exact"]);
                Self::draw(window, cx);
            }
            8 => {
                if app.media.snapshot.position > 0.1 {
                    return Ok(false);
                }
                ensure!(
                    app.audio.show_current && app.media.snapshot.paused,
                    "sentence card could not be restored after closing an active cue"
                );
                self.note("restore sentence card after closing an active cue", app);
                self.current_card_stage = 9;
                return Ok(true);
            }
            9 => return Ok(true),
            _ => unreachable!(),
        }
        self.current_card_stage += 1;
        Ok(false)
    }
    fn shortcut_step(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        match self.shortcut_stage {
            0 => {
                ensure!(
                    app.page == "listening"
                        && app.audio.current_id == "repeat-audio"
                        && app.audio.repeat_mode == PlaybackMode::Normal
                        && app.media.snapshot.paused,
                    "audio shortcut fixture is not ready: page={}, current={}, mode={}, paused={}",
                    app.page,
                    app.audio.current_id,
                    app.audio.repeat_mode.index(),
                    app.media.snapshot.paused
                );
                let ids = app
                    .learning_audios()
                    .iter()
                    .map(|row| text(row, "id"))
                    .collect::<Vec<_>>();
                ensure!(
                    ids.first().map(String::as_str) == Some("selection-audio")
                        && ids.get(1).map(String::as_str) == Some("repeat-audio")
                        && ids.get(2).map(String::as_str) == Some("repeat-other")
                        && ids.len() >= 4,
                    "audio shortcut fixture queue mismatch: {ids:?}"
                );
                app.set(crate::InputKey::Question, "abc", window, cx);
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.focus(window, cx));
                Self::dispatch_audio_shortcut(window, cx, true);
            }
            1 => {
                ensure!(
                    app.audio.current_id == "repeat-audio"
                        && app
                            .inputs
                            .textarea(crate::InputKey::Question)
                            .read(cx)
                            .focus_handle(cx)
                            .is_focused(window)
                        && app.value(crate::InputKey::Question, cx) == "abc",
                    "audio switch shortcut was not isolated from the focused editor"
                );
                self.note("audio switch shortcut respects input focus", app);
                app.set(crate::InputKey::Question, "", window, cx);
                window.focus(&app.focus, cx);
                Self::dispatch_audio_shortcut(window, cx, true);
            }
            2 => {
                let focus_root = window.focused(cx) == Some(app.focus.clone());
                let contexts = window.context_stack();
                ensure!(
                    app.page == "listening"
                        && app.audio.current_id == "repeat-other"
                        && app.media.session.is_audio("repeat-other"),
                    "next audio shortcut did not select the adjacent learning audio: current={}, status={}, focus_root={focus_root}, input_context={}, popup_context={}",
                    app.audio.current_id,
                    app.status,
                    contexts.iter().any(|context| context.contains("Input")),
                    contexts.iter().any(|context| context.contains("PopupMenu"))
                );
                self.note("next audio shortcut selects adjacent learning audio", app);
                Self::dispatch_audio_shortcut(window, cx, false);
            }
            3 => {
                ensure!(
                    app.audio.current_id == "repeat-audio"
                        && app.media.session.is_audio("repeat-audio"),
                    "previous audio shortcut did not return to the adjacent audio: current={}, status={}",
                    app.audio.current_id,
                    app.status
                );
                self.note(
                    "previous audio shortcut returns to adjacent learning audio",
                    app,
                );
                Self::dispatch_audio_shortcut(window, cx, false);
            }
            4 => {
                ensure!(
                    app.audio.current_id == "selection-audio"
                        && app.media.session.is_audio("selection-audio"),
                    "previous audio shortcut did not reach the first queue item: current={}, status={}",
                    app.audio.current_id,
                    app.status
                );
                Self::dispatch_audio_shortcut(window, cx, false);
            }
            5 => {
                ensure!(
                    app.audio.current_id == "selection-audio" && app.status == "已经是第一条音频",
                    "previous audio shortcut wrapped or skipped the first boundary: current={}, status={}",
                    app.audio.current_id,
                    app.status
                );
                self.note("first audio shortcut stops without wrapping", app);
                let last = app
                    .learning_audios()
                    .last()
                    .map(|row| text(row, "id"))
                    .context("audio shortcut fixture has no last item")?;
                app.handle(Action::Audio(last), window, cx);
                app.media.player.set("pause", "yes");
                Self::dispatch_audio_shortcut(window, cx, true);
            }
            6 => {
                let last = app
                    .learning_audios()
                    .last()
                    .map(|row| text(row, "id"))
                    .context("audio shortcut fixture has no last item")?;
                ensure!(
                    app.audio.current_id == last && app.status == "已经是最后一条音频",
                    "next audio shortcut wrapped or skipped the last boundary: current={}, last={}, status={}",
                    app.audio.current_id,
                    last,
                    app.status
                );
                self.note("last audio shortcut stops without wrapping", app);
                app.handle(Action::Audio("repeat-audio".into()), window, cx);
                app.media.player.set("pause", "yes");
                app.media.player.command(["seek", "0", "absolute+exact"]);
            }
            7 => {
                if !Self::eof_fixture_ready(app)
                    || !app.media.snapshot.paused
                    || app.media.snapshot.position > 0.1
                {
                    return Ok(false);
                }
                self.shortcut_stage = 8;
                return Ok(true);
            }
            _ => return Ok(true),
        }
        self.shortcut_stage += 1;
        Ok(false)
    }
    fn audio_switch_shortcut(os: gpui::OperatingSystem, next: bool) -> Keystroke {
        let chord = match (cfg!(target_os = "macos"), next) {
            (true, true) => "cmd-right",
            (true, false) => "cmd-left",
            (false, true) => "ctrl-right",
            (false, false) => "ctrl-left",
        };
        Keystroke::parse_with_os(chord, os).expect("audio switch shortcut")
    }
    fn dispatch_audio_shortcut(window: &Window, cx: &mut Context<AppView>, next: bool) {
        let handle = window.window_handle();
        let stroke = Self::audio_switch_shortcut(cx.platform_info().os, next);
        cx.defer(move |cx| {
            let _ = handle.update(cx, move |_, window, cx| {
                window.draw(cx).clear(cx);
                window.dispatch_keystroke(stroke, cx);
            });
        });
    }
    fn step(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        ensure!(
            self.started.elapsed() < Duration::from_secs(150),
            "audio repeat timeout stage {}, current card stage {}, EOF stage {}, centering stage {}",
            self.stage,
            self.current_card_stage,
            self.eof_stage,
            self.centering.stage
        );
        app.poll_data(window, cx);
        app.media.poll();
        app.poll_audio_sentence_repeat();
        let state = app.media.player.snapshot();
        let observation = json!({"stage":self.stage,"position":state.position,"paused":state.paused,"expected_play":self.plays,"expected_request":self.request,"repeat":state.sentence_repeat.as_ref().map(|r|json!({"id":r.request_id,"play":r.current_play,"finished":r.finished})),"error":state.error});
        if self.observations.last() != Some(&observation) && self.observations.len() < 300 {
            self.observations.push(observation);
        }
        match self.stage {
            0 => {
                app.media.player = Player::without_audio_device();
                app.media.preloader = Player::without_audio_device();
                app.handle(Action::Page("listening".into()), window, cx);
            }
            1 => {
                let switching_audio = (2..=6).contains(&self.shortcut_stage);
                if self.current_card_stage < 9
                    && !switching_audio
                    && app.audio.current_id != "repeat-audio"
                {
                    if !app
                        .audio
                        .audios
                        .iter()
                        .any(|r| text(r, "id") == "repeat-audio")
                    {
                        return Ok(false);
                    }
                    app.handle(Action::Audio("repeat-audio".into()), window, cx);
                    app.media.player.set("pause", "yes");
                    app.media.player.command(["seek", "0", "absolute+exact"]);
                    return Ok(false);
                }
                if self.current_card_stage < 9
                    && !switching_audio
                    && (app.audio.cues.len() != 3
                        || app.media.snapshot.duration <= 0.
                        || app.media.snapshot.path
                            != app
                                .media
                                .session
                                .path
                                .as_ref()
                                .context("audio path")?
                                .to_string_lossy())
                {
                    return Ok(false);
                }
                if self.normal_seek_stage < 6 {
                    if self.normal_seek_stage == 0 {
                        ensure!(
                            app.audio.repeat_mode == PlaybackMode::Normal,
                            "normal-arrow fixture started in sentence mode"
                        );
                        let cues = std::mem::take(&mut app.audio.cues);
                        ensure!(
                            app.audio_seek_step_enabled(),
                            "normal no-subtitle seek button was disabled"
                        );
                        app.audio.cues = cues;
                        self.note("normal no-subtitle seek buttons stay enabled", app);
                        app.media.player.set("pause", "yes");
                        app.media.player.command(["seek", "0", "absolute+exact"]);
                        self.normal_seek_stage = 1;
                        return Ok(false);
                    }
                    if self.normal_seek_stage == 1 {
                        if app.media.snapshot.position > 0.1 {
                            return Ok(false);
                        }
                        window.focus(&app.focus, cx);
                        let key = KeyDownEvent {
                            keystroke: Keystroke::parse("right").expect("right key"),
                            is_held: false,
                            prefer_character_input: false,
                        };
                        ensure!(
                            app.handle_audio_arrow_key(&key, window, cx),
                            "normal audio right arrow not handled"
                        );
                        self.normal_seek_before = app.media.snapshot.position;
                        self.normal_seek_stage = 2;
                        return Ok(false);
                    }
                    if self.normal_seek_stage == 2 {
                        let position = app.media.snapshot.position;
                        let expected = self.normal_seek_before + clarora_gpui::media::SEEK_STEP;
                        if (position - expected).abs() > 0.2 {
                            ensure!(
                                self.started.elapsed() < Duration::from_secs(60),
                                "normal audio right arrow did not seek by the configured step: {position} != {expected}"
                            );
                            return Ok(false);
                        }
                        ensure!(
                            app.media.session.audio_sentence().is_none(),
                            "normal audio right arrow selected a sentence"
                        );
                        self.note(
                            "normal audio right arrow seeks forward instead of next cue",
                            app,
                        );
                        app.media.player.set("pause", "yes");
                        app.media.player.command(["seek", "3.0", "absolute+exact"]);
                        self.normal_seek_stage = 3;
                        return Ok(false);
                    }
                    if self.normal_seek_stage == 3 {
                        if (app.media.snapshot.position - 3.0).abs() > 0.1 {
                            return Ok(false);
                        }
                        window.focus(&app.focus, cx);
                        let key = KeyDownEvent {
                            keystroke: Keystroke::parse("left").expect("left key"),
                            is_held: false,
                            prefer_character_input: false,
                        };
                        ensure!(
                            app.handle_audio_arrow_key(&key, window, cx),
                            "normal audio left arrow not handled"
                        );
                        self.normal_seek_stage = 4;
                        return Ok(false);
                    }
                    if self.normal_seek_stage == 4 {
                        let position = app.media.snapshot.position;
                        let expected = 3.0 - clarora_gpui::media::SEEK_STEP;
                        if (position - expected).abs() > 0.2 {
                            ensure!(
                                self.started.elapsed() < Duration::from_secs(60),
                                "normal audio left arrow did not seek by the configured step: {position} != {expected}"
                            );
                            return Ok(false);
                        }
                        ensure!(
                            app.media.session.audio_sentence().is_none(),
                            "normal audio left arrow selected a sentence"
                        );
                        self.note(
                            "normal audio left arrow seeks backward instead of previous cue",
                            app,
                        );
                        app.media.player.set("pause", "yes");
                        app.media.player.command(["seek", "0", "absolute+exact"]);
                        self.normal_seek_stage = 5;
                        return Ok(false);
                    }
                    if self.normal_seek_stage == 5 {
                        if app.media.snapshot.position > 0.1 {
                            return Ok(false);
                        }
                        self.normal_seek_stage = 6;
                    }
                }
                if !self.shortcut_step(app, window, cx)? {
                    return Ok(false);
                }
                if !self.current_card_step(app, window, cx)? {
                    return Ok(false);
                }
                if !self.eof_replay_step(app, window, cx)? {
                    return Ok(false);
                }
                if std::env::var("CLARORA_ASSISTANT_SELECTION_CHECK").as_deref() == Ok("1")
                    && !self.assistant_selection.step(
                        app,
                        window,
                        cx,
                        &mut self.cases,
                        &mut self.observations,
                    )?
                {
                    return Ok(false);
                }
                app.handle(Action::AudioRepeat(5), window, cx);
                ensure!(
                    app.media.session.audio_sentence().is_some(),
                    "single cue mode did not start"
                );
                self.note("single sentence selected without selecting subtitle", app);
            }
            2 => {
                if !app
                    .media
                    .snapshot
                    .sentence_repeat
                    .as_ref()
                    .is_some_and(|s| s.total_plays.is_none() && s.current_play >= 2)
                {
                    return Ok(false);
                }
                if !self.infinite_seek {
                    app.media.player.set("pause", "yes");
                    app.seek_audio_repeat(0.55, false)?;
                    self.infinite_seek = true;
                    return Ok(false);
                }
                if !app.media.snapshot.paused || (app.media.snapshot.position - 0.55).abs() > 0.04 {
                    return Ok(false);
                }
                self.note("infinite sentence loop supports precise paused seek", app);
                ensure!(
                    app.media.session.audio_sentence().context("loop")?.index == 0,
                    "single loop advanced"
                );
                self.note("real infinite loop repeats only one cue", app);
                app.handle(Action::AudioRepeat(6), window, cx);
                let reopened = Library::open(app.lib.root.clone())?;
                ensure!(
                    app_state::AudioState::new(&reopened).repeat_mode
                        == PlaybackMode::SentenceThree,
                    "repeat preference not persisted"
                );
                self.note("repeat preference survives SQLite reopen", app);
                app.handle(Action::AudioRepeat(7), window, cx);
                ensure!(
                    app.audio.repeat_mode == PlaybackMode::SentenceFive
                        && app.media.session.audio_sentence().is_some(),
                    "five-play sentence mode did not start"
                );
                self.note(
                    "five-play sentence mode starts its own counted request",
                    app,
                );
                let reopened = Library::open(app.lib.root.clone())?;
                ensure!(
                    app_state::AudioState::new(&reopened).repeat_mode == PlaybackMode::SentenceFive,
                    "five-play preference not restored"
                );
                self.note("five-play preference survives SQLite reopen", app);
                app.handle(Action::AudioRepeat(6), window, cx);
            }
            3 => {
                if app
                    .media
                    .session
                    .audio_sentence()
                    .is_none_or(|s| s.index != 1)
                {
                    return Ok(false);
                }
                self.note("three real plays advance to next cue", app);
                app.handle(Action::AudioSentence(-1), window, cx);
                ensure!(
                    app.media
                        .session
                        .audio_sentence()
                        .context("previous")?
                        .index
                        == 0,
                    "previous cue failed"
                );
                app.handle(Action::AudioSentence(1), window, cx);
                app.handle(Action::AudioSentence(1), window, cx);
                ensure!(
                    app.media
                        .session
                        .audio_sentence()
                        .context("rapid next")?
                        .index
                        == 2
                        && app.audio.repeat_mode == PlaybackMode::SentenceThree,
                    "rapid arrows used stale playback"
                );
                self.note(
                    "rapid previous and next retain mode and selected cursor",
                    app,
                );
                app.media.player.set("pause", "yes");
            }
            4 => {
                if !app.media.snapshot.paused {
                    return Ok(false);
                }
                self.request = app
                    .media
                    .session
                    .audio_sentence()
                    .context("seek loop")?
                    .request_id;
                if app
                    .media
                    .snapshot
                    .sentence_repeat
                    .as_ref()
                    .is_none_or(|r| r.request_id != self.request)
                {
                    return Ok(false);
                }
                self.plays = app
                    .media
                    .snapshot
                    .sentence_repeat
                    .as_ref()
                    .unwrap()
                    .current_play;
                app.handle(Action::SeekTo(99.), window, cx);
                ensure!(
                    app.media
                        .session
                        .audio_sentence()
                        .context("seek preserves")?
                        .request_id
                        == self.request
                        && app.audio.repeat_mode == PlaybackMode::SentenceThree,
                    "timeline changed request/mode"
                );
            }
            5 => {
                if !self.finite_resume {
                    if app.media.snapshot.position < 2.4
                        || app.media.snapshot.position > 2.5
                        || !app.media.snapshot.paused
                    {
                        return Ok(false);
                    }
                    ensure!(
                        app.media
                            .snapshot
                            .sentence_repeat
                            .as_ref()
                            .is_some_and(
                                |r| r.request_id == self.request && r.current_play == self.plays
                            ),
                        "timeline reset native play counter: expected request={} play={}, actual={:?}",
                        self.request,
                        self.plays,
                        app.media.snapshot.sentence_repeat
                    );
                    self.note(
                        "timeline clamps to selected sentence and preserves pause/request",
                        app,
                    );
                    app.handle(Action::SeekTo(2.2), window, cx);
                    app.handle(Action::Play, window, cx);
                    self.finite_resume = true;
                    return Ok(false);
                }
                if app.media.snapshot.paused
                    || !app
                        .media
                        .snapshot
                        .sentence_repeat
                        .as_ref()
                        .is_some_and(|r| {
                            r.request_id == self.request
                                && r.current_play >= self.plays
                                && !r.finished
                        })
                {
                    return Ok(false);
                }
                self.note(
                    "resume after paused positioning rearms the same sentence request",
                    app,
                );
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |s, cx| s.focus(window, cx));
                let key = KeyDownEvent {
                    keystroke: Keystroke::parse("left").expect("left key"),
                    is_held: false,
                    prefer_character_input: false,
                };
                ensure!(
                    !app.handle_audio_arrow_key(&key, window, cx),
                    "editor arrows were stolen"
                );
                window.focus(&app.focus, cx);
                ensure!(
                    app.handle_audio_arrow_key(&key, window, cx),
                    "audio arrow not handled"
                );
                ensure!(
                    app.media
                        .session
                        .audio_sentence()
                        .context("keyboard")?
                        .index
                        == 1,
                    "left did not select previous cue"
                );
                self.note("actual key handler respects editor focus", app);
                app.handle(Action::Word(0.4, 0.5, "Alpha".into(), false), window, cx);
                ensure!(
                    app.media.session.audio_sentence().context("word")?.index == 0
                        && app.audio.repeat_mode == PlaybackMode::SentenceThree,
                    "subtitle click exited repetition"
                );
                self.note("subtitle selection retains three-play mode", app);
                app.media.player.set("pause", "yes");
                app.seek_audio_repeat(0.55, false)?;
            }
            6 => {
                if !app.media.snapshot.paused || (app.media.snapshot.position - 0.55).abs() > 0.04 {
                    return Ok(false);
                }
                self.note("paused in-sentence position observed before leaving", app);
                app.handle(Action::Page("settings".into()), window, cx);
                ensure!(
                    app.audio.repeat_mode == PlaybackMode::SentenceThree
                        && app.media.session.audio_sentence().is_none(),
                    "page lost preference or left native repeat active"
                );
                app.handle(Action::Page("listening".into()), window, cx);
            }
            7 => {
                if !app.media.session.audio_sentence().is_some_and(|s| {
                    app.media.snapshot.paused
                        && app
                            .media
                            .snapshot
                            .sentence_repeat
                            .as_ref()
                            .is_some_and(|r| r.request_id == s.request_id)
                }) {
                    return Ok(false);
                }
                ensure!(
                    app.media.session.audio_sentence().unwrap().index == 0,
                    "return restored stale player position instead of selected sentence"
                );
                if (app.media.snapshot.position - 0.55).abs() > 0.04 {
                    return Ok(false);
                }
                self.note("returning to audio retains repeat preference", app);
                app.handle(Action::Audio("repeat-other".into()), window, cx);
            }
            8 => {
                if app.audio.current_id != "repeat-other"
                    || app.media.session.audio_sentence().is_none()
                {
                    return Ok(false);
                }
                ensure!(
                    app.audio.repeat_mode == PlaybackMode::SentenceThree
                        && app
                            .media
                            .session
                            .audio_sentence()
                            .is_some_and(|s| s.index == 0),
                    "audio switch lost mode or started on old cue"
                );
                self.note("audio switch starts a new sentence request", app);
                app.handle(Action::AudioSentence(1), window, cx);
                app.handle(Action::AudioSentence(1), window, cx);
            }
            9 => {
                if !app
                    .media
                    .snapshot
                    .sentence_repeat
                    .as_ref()
                    .is_some_and(|s| {
                        s.finished
                            && app
                                .media
                                .session
                                .audio_sentence()
                                .is_some_and(|session| session.request_id == s.request_id)
                    })
                {
                    return Ok(false);
                }
                ensure!(
                    app.media.session.audio_sentence().context("last")?.index == 2
                        && app.audio.current_id == "repeat-other"
                        && app.media.snapshot.paused,
                    "last cue did not stop"
                );
                self.note(
                    "last cue stops after three and does not auto-switch audio",
                    app,
                );
                self.click_audio_play(
                    "native play after three-play sentence finish",
                    app,
                    window,
                    cx,
                )?;
            }
            10 => {
                if app.media.snapshot.paused
                    || app
                        .media
                        .snapshot
                        .sentence_repeat
                        .as_ref()
                        .is_none_or(|s| s.finished)
                {
                    return Ok(false);
                }
                self.note("play restarts finished sentence from first repetition", app);
                app.handle(Action::AudioRepeat(0), window, cx);
                ensure!(
                    app.media.session.audio_sentence().is_none()
                        && app.audio.repeat_mode == PlaybackMode::Normal,
                    "exit repetition failed"
                );
                self.note("ordinary playback clears only audio sentence repeat", app);
                let cues = std::mem::take(&mut app.audio.cues);
                app.handle(Action::AudioRepeat(6), window, cx);
                ensure!(
                    app.audio.repeat_mode == PlaybackMode::Normal
                        && app.media.session.audio_sentence().is_none(),
                    "invalid subtitle mode was accepted"
                );
                app.audio.cues = cues;
                self.note(
                    "missing subtitles reject repetition without changing mode",
                    app,
                );
                app.handle(Action::AudioRepeat(5), window, cx);
                app.handle(Action::AudioClipMode, window, cx);
                app.handle(Action::Boundary(0.3, true), window, cx);
                app.handle(Action::Boundary(0.7, false), window, cx);
                ensure!(
                    app.audio.repeat_mode == PlaybackMode::Ab
                        && app.media.session.mode == PlaybackMode::Ab
                        && app.media.session.audio_sentence().is_none(),
                    "A/B conflicts with sentence request"
                );
                self.note("A/B capture replaces sentence loop explicitly", app);
                app.handle(Action::AudioClipMode, window, cx);
                app.handle(Action::AudioRepeat(5), window, cx);
                ensure!(
                    app.open(app.lib.root.join("media/resume-video.mp4")),
                    "direct video open failed"
                );
                ensure!(
                    app.media.session.audio_sentence().is_none()
                        && app.audio.repeat_mode == PlaybackMode::Sentence
                        && app.media.session.mode == PlaybackMode::Normal
                        && app.video.sentence_repeat.is_none(),
                    "audio repetition leaked into video"
                );
                self.note(
                    "direct video open releases audio request without changing video mode",
                    app,
                );
            }
            11 => {
                if !self.audio_selection.step(
                    app,
                    window,
                    cx,
                    &mut self.cases,
                    &mut self.observations,
                )? {
                    return Ok(false);
                }
            }
            12 => {
                if !self
                    .centering
                    .step(app, window, cx, &mut self.cases, &mut self.observations)?
                {
                    return Ok(false);
                }
                self.report(true, None)?;
                return Ok(true);
            }
            _ => {}
        }
        self.stage += 1;
        Ok(false)
    }
}
impl diagnostics::Probe for Probe {
    fn cleanup(&mut self, _app: &mut AppView, _window: &mut Window, cx: &mut Context<AppView>) {
        self.audio_selection.cleanup(cx);
        self.assistant_selection.cleanup(cx);
    }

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
}
