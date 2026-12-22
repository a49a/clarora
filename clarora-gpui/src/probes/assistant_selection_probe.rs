//! Native pointer and keyboard coverage for the assistant question editor.
use crate::*;
use gpui_kit::base::TextSelection;

#[derive(Clone, Copy)]
struct Scenario {
    name: &'static str,
    question: &'static str,
    selection: &'static str,
    start: usize,
    end: usize,
    result: &'static str,
    key: &'static str,
}

const SCENARIOS: [Scenario; 4] = [
    Scenario {
        name: "mouse selection and backspace edit assistant question",
        question: "before REMOVE after",
        selection: "REMOVE",
        start: 7,
        end: 13,
        result: "before  after",
        key: "backspace",
    },
    Scenario {
        name: "mouse selection deletes Chinese and emoji without splitting characters",
        question: "prefix 中文🌱 tail",
        selection: "中文🌱",
        start: 7,
        end: 11,
        result: "prefix  tail",
        key: "backspace",
    },
    Scenario {
        name: "mouse selection across wrapped multilingual text deletes correctly",
        question: "before REMOVE REMOVE REMOVE REMOVE REMOVE REMOVE REMOVE REMOVE REMOVE REMOVE REMOVE REMOVE 中文🌱 after",
        selection: "REMOVE REMOVE REMOVE REMOVE REMOVE REMOVE REMOVE REMOVE REMOVE REMOVE REMOVE REMOVE 中文🌱",
        start: 7,
        end: 95,
        result: "before  after",
        key: "backspace",
    },
    Scenario {
        name: "mouse selection and forward delete edit assistant question",
        question: "before REMOVE after",
        selection: "REMOVE",
        start: 7,
        end: 13,
        result: "before  after",
        key: "delete",
    },
];
const REPLY: &str =
    "A selectable assistant response should remain available for follow-up questions.";
const REPLY_SECOND: &str =
    "A second selectable assistant response keeps the full-answer menu available.";
const DOUBLE_CLICK_QUESTION: &str = "Double click 这里\nselect 全部 🌱";
const TABLE_REPLY: &str = "| 英文搭配 | 中文释义 |\n| --- | --- |\n| **produce energy** | 产生能量 |\n| **produce electricity** | 发电；产生电力 |\n";
const TABLE_COPY_PARTS: [&str; 4] = [
    "produce energy",
    "产生能量",
    "produce electricity",
    "发电；产生电力",
];

pub(crate) struct Probe {
    stage: u8,
    started: Instant,
    clipboard: Option<ClipboardItem>,
    cues: Vec<Cue>,
    selection_valid: bool,
    question_focused: bool,
    offer_valid: bool,
    scenario: usize,
    original_viewport: Size<Pixels>,
    background_selection: Option<std::ops::Range<usize>>,
    context_menu_selected: String,
    reply_end: Point<Pixels>,
    clipboard_touched: bool,
}

impl Probe {
    pub(crate) fn new() -> Self {
        Self {
            stage: 0,
            started: Instant::now(),
            clipboard: None,
            cues: Vec::new(),
            selection_valid: false,
            question_focused: false,
            offer_valid: false,
            scenario: 0,
            original_viewport: size(px(0.), px(0.)),
            background_selection: None,
            context_menu_selected: String::new(),
            reply_end: point(px(0.), px(0.)),
            clipboard_touched: false,
        }
    }

    fn assistant_left(app: &AppView, window: &Window) -> f32 {
        let viewport = f32::from(window.viewport_size().width);
        if !app.assistant_open {
            return viewport;
        }
        if app.assistant_embedded {
            return (viewport - app.assistant_width).max(0.);
        }
        if app.navigation_open { 224. } else { 0. }
    }

    fn selection_points_in_bounds(
        bounds: Bounds<Pixels>,
    ) -> Result<(Point<Pixels>, Point<Pixels>)> {
        ensure!(
            bounds.size.width > px(100.) && bounds.size.height > px(10.),
            "assistant reply text bounds too small: {bounds:?}"
        );
        let y = bounds.top() + px(10.);
        let start = point(bounds.left() + px(15.), y);
        let end = point((bounds.left() + px(140.)).min(bounds.right() - px(8.)), y);
        Ok((start, end))
    }

    fn reply_selection_points(
        app: &AppView,
        _window: &Window,
        cx: &mut Context<AppView>,
    ) -> Result<(Point<Pixels>, Point<Pixels>)> {
        let bounds = app
            .assistant
            .history_view
            .as_ref()
            .context("assistant history view missing")?
            .read(cx)
            .answer_bounds()
            .context("assistant reply text bounds not painted")?;
        Self::selection_points_in_bounds(bounds)
    }

    fn conversation_reply_selection_points(
        app: &AppView,
        cx: &mut Context<AppView>,
        turn_number: usize,
    ) -> Result<(Point<Pixels>, Point<Pixels>)> {
        let bounds = app
            .assistant
            .history_view
            .as_ref()
            .context("assistant history view missing")?
            .read(cx)
            .answer_bounds_for_turn(turn_number)
            .with_context(|| {
                format!("conversation assistant turn {turn_number} bounds not painted")
            })?;
        Self::selection_points_in_bounds(bounds)
    }

    fn restore_clipboard(&mut self, cx: &mut App) {
        cx.write_to_clipboard(
            self.clipboard
                .clone()
                .unwrap_or_else(|| ClipboardItem::new_string(String::new())),
        );
        self.clipboard_touched = false;
    }

    pub(crate) fn cleanup(&mut self, cx: &mut App) {
        if self.clipboard_touched {
            self.restore_clipboard(cx);
        }
    }

    fn draw(window: &Window, cx: &mut Context<AppView>) {
        let handle = window.window_handle();
        cx.defer(move |cx| {
            // Failure cleanup can remove the window before this deferred draw.
            let _ = handle.update(cx, |_, window, cx| window.draw(cx).clear(cx));
        });
    }

    pub(crate) fn positions(
        app: &AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
        start_index: usize,
        end_index: usize,
        require_audio_underlay: bool,
    ) -> Result<(Point<Pixels>, Point<Pixels>)> {
        let viewport = window.viewport_size();
        let left = if require_audio_underlay {
            Self::assistant_left(app, window) as usize
        } else {
            0
        };
        let right = f32::from(viewport.width) as usize;
        let bottom = f32::from(viewport.height) as usize;
        let underlay = app.subtitle_text.borrow().probe_audio_bounds();
        let list = app.audio.scroll.viewport_bounds();
        app.inputs.textarea(crate::InputKey::Question).update(cx, |state, cx| {
            let mut start = None;
            let mut end = None;
            for y in (0..bottom).step_by(2) {
                for x in (left..right).step_by(2) {
                    let position = point(px(x as f32), px(y as f32));
                    match state.character_index_for_point(position, window, cx) {
                        Some(index)
                            if start.is_none()
                                && index == start_index
                                && (!require_audio_underlay
                                    || (list.contains(&position)
                                        && underlay
                                            .iter()
                                            .any(|bounds| bounds.contains(&position)))) =>
                        {
                            start = Some(position)
                        }
                        Some(index)
                            if end.is_none()
                                && index == end_index
                                && start.is_some_and(|p: Point<Pixels>| p.y <= position.y) =>
                        {
                            end = Some(position)
                        }
                        _ => {}
                    }
                    if let (Some(start), Some(end)) = (start, end) {
                        return Ok((start, end));
                    }
                }
            }
            anyhow::bail!(
                "could not locate question selection: audio underlay required={require_audio_underlay}, {} fragments, list {list:?}",
                underlay.len(),
            )
        })
    }

    fn dispatch_keys(window: &Window, cx: &mut Context<AppView>, keys: Vec<&'static str>) {
        let handle = window.window_handle();
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, cx| {
                    for key in keys {
                        window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
                    }
                    window.draw(cx).clear(cx);
                })
                .expect("dispatch assistant editing keys");
        });
    }

    fn background_positions(
        app: &AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<(Point<Pixels>, Point<Pixels>, Point<Pixels>)> {
        let viewport = window.viewport_size();
        let panel_left = Self::assistant_left(app, window);
        ensure!(
            app.assistant_open && panel_left < f32::from(viewport.width) - 24.,
            "assistant panel is not visible beside the background editor"
        );
        app.inputs
            .textarea(crate::InputKey::SpeakingAnswerDraft)
            .update(cx, |state, cx| {
                let bounds = state
                    .text_bounds()
                    .context("background editor text bounds not painted")?;
                ensure!(
                    bounds.size.width > px(60.) && bounds.size.height > px(10.),
                    "background editor text bounds too small: {bounds:?}"
                );
                let width = f32::from(bounds.size.width) as usize;
                let height = f32::from(bounds.size.height) as usize;
                for offset in (4..height.saturating_sub(2)).step_by(4).take(64) {
                    let y = bounds.top() + px(offset as f32);
                    let mut first = None;
                    let mut last = None;
                    for x in (4..width.saturating_sub(2)).step_by(6) {
                        let position = point(bounds.left() + px(x as f32), y);
                        if let Some(index) = state.character_index_for_point(position, window, cx) {
                            first.get_or_insert((position, index));
                            last = Some((position, index));
                        }
                    }
                    if let (Some((start, a)), Some((end, b))) = (first, last)
                        && b > a + 4
                    {
                        return Ok((start, end, point(px(panel_left + 60.), y)));
                    }
                }
                anyhow::bail!(
                    "could not locate the background editor across the sidebar: panel_left={panel_left:?} bounds={bounds:?}"
                )
            })
    }

    pub(crate) fn step(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
        cases: &mut Vec<Value>,
        observations: &mut Vec<Value>,
    ) -> Result<bool> {
        match self.stage {
            0 => {
                app.open_assistant(window, cx);
                app.assistant.settle_slide(true);
                cx.notify();
            }
            1 => {
                if app.chat.is_loading() || app.chat.context != clarora_gpui::assistant::CONTEXT {
                    return Ok(false);
                }
                self.clipboard = cx.read_from_clipboard();
                self.cues = app.audio.cues.clone();
                for cue in &mut app.audio.cues {
                    cue.text = "background subtitle ".repeat(18);
                }
                app.audio.scroll.reset(app.audio.cues.len());
                app.refresh_saved_ranges();
            }
            2 => {
                app.set(
                    crate::InputKey::Question,
                    SCENARIOS[self.scenario].question,
                    window,
                    cx,
                );
                app.assistant.offer = None;
                window.focus(&app.focus, cx);
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            3 => {
                if self.started.elapsed() < Duration::from_millis(250) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let scenario = SCENARIOS[self.scenario];
                let overlay = !app.assistant_embedded && !app.assistant_page_mode;
                let (start, end, underlay_used) =
                    match Self::positions(app, window, cx, scenario.start, scenario.end, overlay) {
                        Ok((start, end)) => (start, end, overlay),
                        Err(error) if overlay => {
                            // The assistant may be a narrow overlay that does not
                            // cover visible subtitle glyphs. Selection behaviour is
                            // still checked; the overlap case is recorded as absent.
                            let (start, end) = Self::positions(
                                app,
                                window,
                                cx,
                                scenario.start,
                                scenario.end,
                                false,
                            )
                            .map_err(|_| error)?;
                            (start, end, false)
                        }
                        Err(error) => return Err(error),
                    };
                observations.push(json!({
                    "scenario":scenario.name,
                    "underlay_used":underlay_used,
                    "assistant_drag_start":[f32::from(start.x), f32::from(start.y)],
                    "assistant_drag_end":[f32::from(end.x), f32::from(end.y)],
                    "audio_list":[
                        f32::from(app.audio.scroll.viewport_bounds().left()),
                        f32::from(app.audio.scroll.viewport_bounds().top()),
                        f32::from(app.audio.scroll.viewport_bounds().right()),
                        f32::from(app.audio.scroll.viewport_bounds().bottom())
                    ]
                }));
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(start),
                        native_probe_input::MouseEvent::Drag(end),
                        native_probe_input::MouseEvent::Up(end),
                    ],
                )?;
                self.started = Instant::now();
            }
            4 => {
                if self.started.elapsed() < Duration::from_millis(400) {
                    return Ok(false);
                }
                let scenario = SCENARIOS[self.scenario];
                let selection = app
                    .inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.selected_text_range(false, window, cx));
                let focused = app
                    .inputs
                    .textarea(crate::InputKey::Question)
                    .read(cx)
                    .focus_handle(cx);
                self.offer_valid = app
                    .assistant
                    .offer
                    .as_ref()
                    .is_some_and(|(r, _)| r.text == scenario.selection);
                observations.push(json!({
                    "scenario":scenario.name,
                    "assistant_selection":selection.as_ref().map(|s| [s.range.start,s.range.end]),
                    "question_focused":focused.is_focused(window),
                    "subtitle_focused":app.subtitle_text.borrow().focus.is_focused(window),
                    "offer_matches":self.offer_valid
                }));
                self.selection_valid = selection
                    .as_ref()
                    .is_some_and(|s| s.range == (scenario.start..scenario.end));
                self.question_focused = focused.is_focused(window);
                Self::dispatch_keys(window, cx, vec![scenario.key]);
                self.started = Instant::now();
            }
            5 => {
                if self.started.elapsed() < Duration::from_millis(200) {
                    return Ok(false);
                }
                let scenario = SCENARIOS[self.scenario];
                observations.push(json!({
                    "scenario":scenario.name,
                    "offer_after_edit":app.assistant.offer.is_some()
                }));
                ensure!(
                    app.value(crate::InputKey::Question, cx) == scenario.result,
                    "{} did not remove selected question text; selection={}, focus={}",
                    scenario.key,
                    self.selection_valid,
                    self.question_focused
                );
                ensure!(
                    self.selection_valid && self.question_focused && self.offer_valid,
                    "question editor lost its selection, focus or AI quote offer"
                );
                ensure!(
                    app.audio.current_id == "repeat-audio"
                        && app.media.snapshot.paused
                        && !app.subtitle_text.borrow().has_selection(),
                    "editing the question changed audio playback or selected background subtitles"
                );
                let after = cx.read_from_clipboard();
                ensure!(
                    self.clipboard == after
                        || (self.clipboard.is_none()
                            && after
                                .as_ref()
                                .is_none_or(|item| item.text().as_deref() == Some(""))),
                    "assistant selection changed the clipboard"
                );
                cases.push(json!({"case":scenario.name,"passed":true}));
                self.scenario += 1;
                if self.scenario < SCENARIOS.len() {
                    self.stage = 2;
                    return Ok(false);
                }
            }
            6 => {
                app.assistant.offer = None;
                app.chat.id = "assistant-selection-probe".into();
                app.chat.history = vec![json!({"role":"assistant","content":REPLY})];
                app.sync_assistant_history(cx);
                cx.notify();
                Self::draw(window, cx);
            }
            7 => {
                let bounds = app.assistant.scroll.bounds();
                let (start, end) = match Self::reply_selection_points(app, window, cx) {
                    Ok(points) => points,
                    Err(_) if self.started.elapsed() < Duration::from_secs(2) => {
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    Err(error) => return Err(error),
                };
                self.reply_end = end;
                observations.push(json!({
                    "assistant_reply_start":[f32::from(start.x), f32::from(start.y)],
                    "assistant_reply_end":[f32::from(end.x), f32::from(end.y)],
                    "assistant_history_top":f32::from(bounds.top())
                }));
                native_probe_input::send(
                    window,
                    cx,
                    vec![native_probe_input::MouseEvent::Down(start)],
                )?;
                self.started = Instant::now();
            }
            8 => {
                if self.started.elapsed() < Duration::from_millis(200) {
                    return Ok(false);
                }
                Self::draw(window, cx);
            }
            9 => {
                let end = self.reply_end;
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Drag(end),
                        native_probe_input::MouseEvent::Up(end),
                    ],
                )?;
                self.started = Instant::now();
            }
            10 => {
                if app.assistant.offer.is_none() && self.started.elapsed() < Duration::from_secs(2)
                {
                    if self.started.elapsed() >= Duration::from_millis(250) {
                        Self::draw(window, cx);
                    }
                    return Ok(false);
                }
                let reference = app
                    .assistant
                    .offer
                    .as_ref()
                    .map(|(reference, _)| reference.clone())
                    .context("mouse selection in assistant reply did not offer an AI quote")?;
                ensure!(
                    !reference.text.is_empty() && REPLY.contains(&reference.text),
                    "assistant reply quote did not contain the selected text"
                );
                app.handle(Action::AssistantQuote(reference.clone()), window, cx);
                ensure!(
                    app.assistant.references.last() == Some(&reference),
                    "assistant reply selection did not become an AI reference"
                );
                app.handle(Action::AssistantRemove(0), window, cx);
                ensure!(
                    app.assistant.references.is_empty(),
                    "assistant reply reference could not be removed"
                );
                app.chat.history.clear();
                app.assistant.offer = None;
                cases.push(json!({"case":"mouse selection in assistant reply can be quoted","passed":true}));
            }
            11 => {
                app.set(crate::InputKey::Question, "Hello 🌱\n第二行", window, cx);
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.focus(window, cx));
                Self::draw(window, cx);
            }
            12 => {
                Self::dispatch_keys(
                    window,
                    cx,
                    vec![
                        if cfg!(target_os = "macos") {
                            "cmd-a"
                        } else {
                            "ctrl-a"
                        },
                        "backspace",
                    ],
                );
                self.started = Instant::now();
            }
            13 => {
                if self.started.elapsed() < Duration::from_millis(200) {
                    return Ok(false);
                }
                ensure!(
                    app.value(crate::InputKey::Question, cx).is_empty(),
                    "multiline select-all and backspace failed"
                );
                cases.push(json!({"case":"select all and delete multiline multilingual question","passed":true}));
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| {
                        state.insert("A🌱", window, cx);
                    });
                Self::draw(window, cx);
            }
            14 => {
                Self::dispatch_keys(window, cx, vec!["backspace"]);
                self.started = Instant::now();
            }
            15 => {
                if self.started.elapsed() < Duration::from_millis(200) {
                    return Ok(false);
                }
                ensure!(
                    app.value(crate::InputKey::Question, cx) == "A",
                    "ordinary backspace split or retained emoji"
                );
                cases.push(
                    json!({"case":"ordinary backspace removes a complete emoji","passed":true}),
                );
                app.set(crate::InputKey::Question, "", window, cx);
                app.assistant.offer = None;
                Self::draw(window, cx);
            }
            16 => {
                let sidebar_left = px(Self::assistant_left(app, window));
                let list = app.audio.scroll.viewport_bounds();
                let bounds = app
                    .subtitle_text
                    .borrow()
                    .probe_audio_bounds()
                    .into_iter()
                    .find(|bounds| {
                        bounds.size.width > px(20.)
                            && bounds.left() >= list.left()
                            && bounds.right() < sidebar_left - px(8.)
                            && bounds.top() < list.bottom() - px(8.)
                            && bounds.bottom() > list.top() + px(8.)
                    })
                    .context("no uncovered subtitle fragment available for mouse selection")?;
                let y = (bounds.top() + bounds.size.height / 2.)
                    .clamp(list.top() + px(4.), list.bottom() - px(4.));
                let start = point(bounds.left() + px(2.), y);
                let end = point(bounds.right() - px(2.), y);
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(start),
                        native_probe_input::MouseEvent::Drag(end),
                        native_probe_input::MouseEvent::Up(end),
                    ],
                )?;
                self.started = Instant::now();
            }
            17 => {
                if self.started.elapsed() < Duration::from_millis(400) {
                    return Ok(false);
                }
                let reference = app
                    .assistant
                    .offer
                    .as_ref()
                    .map(|(reference, _)| reference)
                    .context("uncovered subtitle selection did not offer an AI quote")?;
                ensure!(
                    !reference.text.is_empty()
                        && "background subtitle ".contains(&reference.text)
                        && app.subtitle_text.borrow().has_selection(),
                    "uncovered subtitle selection no longer produces the correct quote"
                );
                cases.push(json!({"case":"uncovered subtitle selection still offers an AI quote","passed":true}));
                app.assistant.offer = None;
                app.subtitle_text.borrow_mut().clear();
                Self::draw(window, cx);
            }
            18 => {
                let sidebar_left = px(Self::assistant_left(app, window));
                let list = app.audio.scroll.viewport_bounds();
                let bounds = app
                    .subtitle_text
                    .borrow()
                    .probe_audio_bounds()
                    .into_iter()
                    .find(|bounds| {
                        bounds.size.width > px(20.)
                            && bounds.left() >= list.left()
                            && bounds.right() < sidebar_left - px(50.)
                            && bounds.top() < list.bottom() - px(8.)
                            && bounds.bottom() > list.top() + px(8.)
                    })
                    .context("no uncovered subtitle fragment available for cross-sidebar drag")?;
                let y = (bounds.top() + bounds.size.height / 2.)
                    .clamp(list.top() + px(4.), list.bottom() - px(4.));
                let start = point(bounds.left() + px(2.), y);
                let end = point(sidebar_left + px(30.), y);
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(start),
                        native_probe_input::MouseEvent::Drag(end),
                        native_probe_input::MouseEvent::Up(end),
                    ],
                )?;
                self.started = Instant::now();
            }
            19 => {
                if self.started.elapsed() < Duration::from_millis(400) {
                    return Ok(false);
                }
                ensure!(
                    app.assistant.offer.is_some()
                        && app.subtitle_text.borrow().has_selection()
                        && !app.assistant.dragging
                        && app.assistant.press.is_none(),
                    "subtitle drag into the sidebar did not finish and offer an AI quote"
                );
                cases.push(json!({"case":"subtitle drag into assistant finishes with an AI quote","passed":true}));
                app.assistant.offer = None;
                app.subtitle_text.borrow_mut().clear();
                self.original_viewport = window.viewport_size();
                window.resize(size(px(760.), px(700.)));
                self.started = Instant::now();
            }
            20 => {
                if (f32::from(window.viewport_size().width) - 760.).abs() > 2. {
                    ensure!(
                        self.started.elapsed() < Duration::from_secs(3),
                        "narrow window did not resize"
                    );
                    return Ok(false);
                }
                app.set(crate::InputKey::Question, SCENARIOS[0].question, window, cx);
                window.focus(&app.focus, cx);
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |input, cx| input.focus(window, cx));
                Self::draw(window, cx);
            }
            21 => {
                let scenario = SCENARIOS[0];
                let (start, end) =
                    Self::positions(app, window, cx, scenario.start, scenario.end, false)?;
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(start),
                        native_probe_input::MouseEvent::Drag(end),
                        native_probe_input::MouseEvent::Up(end),
                    ],
                )?;
                self.started = Instant::now();
            }
            22 => {
                if self.started.elapsed() < Duration::from_millis(400) {
                    return Ok(false);
                }
                let selection = app
                    .inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.selected_text_range(false, window, cx));
                // Hidden diagnostics are not the key window; selection plus the
                // backspace result below proves the question input receives keys.
                ensure!(
                    selection.as_ref().is_some_and(|s| s.range == (7..13)),
                    "narrow assistant lost question selection: {selection:?}"
                );
                // The hidden diagnostic window can lose key-window focus after
                // resize; restore the input focus before exercising backspace.
                window.focus(&app.focus, cx);
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |input, cx| input.focus(window, cx));
                Self::draw(window, cx);
                Self::dispatch_keys(window, cx, vec!["backspace"]);
                self.started = Instant::now();
            }
            23 => {
                if self.started.elapsed() < Duration::from_millis(200) {
                    return Ok(false);
                }
                ensure!(
                    app.value(crate::InputKey::Question, cx) == SCENARIOS[0].result
                        && !app.subtitle_text.borrow().has_selection(),
                    "narrow assistant deletion failed or affected background subtitles"
                );
                cases.push(
                    json!({"case":"narrow assistant mouse selection and backspace","passed":true}),
                );
                window.resize(self.original_viewport);
                self.started = Instant::now();
            }
            24 => {
                if (f32::from(window.viewport_size().width - self.original_viewport.width)).abs()
                    > 2.
                {
                    ensure!(
                        self.started.elapsed() < Duration::from_secs(3),
                        "original window size was not restored"
                    );
                    return Ok(false);
                }
                app.set(crate::InputKey::Question, "", window, cx);
                app.assistant.offer = None;
                if app.assistant_page_mode {
                    app.handle(Action::Assistant, window, cx);
                }
                app.handle(Action::Page("speaking".into()), window, cx);
                app.set(
                    crate::InputKey::SpeakingAnswerDraft,
                    "background selection words ".repeat(40),
                    window,
                    cx,
                );
                window.focus(&app.focus, cx);
                Self::draw(window, cx);
            }
            25 => {
                let (start, end, later) = Self::background_positions(app, window, cx)?;
                observations.push(json!({
                    "background_start":[f32::from(start.x), f32::from(start.y)],
                    "background_end":[f32::from(end.x), f32::from(end.y)],
                    "background_later":[f32::from(later.x), f32::from(later.y)]
                }));
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(start),
                        native_probe_input::MouseEvent::Drag(end),
                        native_probe_input::MouseEvent::Drag(later),
                        native_probe_input::MouseEvent::Up(later),
                    ],
                )?;
                self.started = Instant::now();
            }
            26 => {
                if self.started.elapsed() < Duration::from_millis(400) {
                    return Ok(false);
                }
                let selection = app
                    .inputs
                    .textarea(crate::InputKey::SpeakingAnswerDraft)
                    .update(cx, |state, cx| state.selected_text_range(false, window, cx));
                let range = selection
                    .filter(|s| !s.range.is_empty())
                    .context("background editor drag did not select text")?
                    .range;
                observations.push(json!({
                    "background_selection_before":[range.start, range.end],
                    "press_remaining":app.assistant.press.is_some(),
                    "dragging":app.assistant.dragging
                }));
                ensure!(
                    app.inputs
                        .textarea(crate::InputKey::SpeakingAnswerDraft)
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(window)
                        && app.assistant.offer.is_some(),
                    "background editor drag lost focus or did not offer an AI quote"
                );
                self.background_selection = Some(range);
                self.started = Instant::now();
            }
            27 => {
                if self.started.elapsed() < Duration::from_millis(250) {
                    return Ok(false);
                }
                let selection = app
                    .inputs
                    .textarea(crate::InputKey::SpeakingAnswerDraft)
                    .update(cx, |state, cx| state.selected_text_range(false, window, cx));
                observations.push(json!({
                    "background_selection_after":selection.as_ref().map(|s| [s.range.start, s.range.end])
                }));
                ensure!(
                    selection.as_ref().map(|s| &s.range) == self.background_selection.as_ref(),
                    "background editor remained in drag-selection mode after mouse-up"
                );
                ensure!(
                    !app.assistant.dragging
                        && app.assistant.press.is_none()
                        && app.assistant.offer.is_some(),
                    "background editor drag into assistant left a stale drag state"
                );
                cases.push(json!({"case":"background editor drag into assistant finishes selection","passed":true}));
                app.assistant.offer = None;
                app.handle(Action::Page("listening".into()), window, cx);
            }
            28 => {
                if app.audio.current_id != "repeat-audio"
                    || app.loads.restore_pending
                    || app.media.snapshot.path
                        != app
                            .media
                            .session
                            .path
                            .as_ref()
                            .context("audio path")?
                            .to_string_lossy()
                    || !app.media.snapshot.paused
                {
                    return Ok(false);
                }
                app.audio.cues = std::mem::take(&mut self.cues);
                app.audio.scroll.reset(app.audio.cues.len());
                app.refresh_saved_ranges();
                app.set(crate::InputKey::Question, DOUBLE_CLICK_QUESTION, window, cx);
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.focus(window, cx));
                Self::draw(window, cx);
            }
            29 => {
                let (position, _) = Self::positions(app, window, cx, 2, 3, false)?;
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(position),
                        native_probe_input::MouseEvent::Up(position),
                        native_probe_input::MouseEvent::DownCount(position, 2),
                        native_probe_input::MouseEvent::UpCount(position, 2),
                    ],
                )?;
                self.started = Instant::now();
            }
            30 => {
                if self.started.elapsed() < Duration::from_millis(250) {
                    return Ok(false);
                }
                let selection = app
                    .inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.selected_text_range(false, window, cx))
                    .context("double click did not select the question")?
                    .range;
                observations.push(
                    json!({"double_click_selection":[selection.start,selection.end],
                    "expected_utf16_length":DOUBLE_CLICK_QUESTION.encode_utf16().count()}),
                );
                ensure!(
                    selection == (0..DOUBLE_CLICK_QUESTION.encode_utf16().count())
                        && app.value(crate::InputKey::Question, cx) == DOUBLE_CLICK_QUESTION,
                    "double click did not select the entire multilingual question: {selection:?}"
                );
                cases.push(json!({"case":"double click selects the entire multilingual assistant question","passed":true}));
                // A normal click must still collapse the full selection to a caret.
                let (position, _) = Self::positions(app, window, cx, 2, 3, false)?;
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
            31 => {
                if self.started.elapsed() < Duration::from_millis(250) {
                    return Ok(false);
                }
                let selection = app
                    .inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.selected_text_range(false, window, cx))
                    .context("single click did not place the caret")?
                    .range;
                ensure!(
                    selection == (2..2),
                    "single click did not place the caret: {selection:?}"
                );
                cases.push(json!({"case":"single click still places the assistant question caret","passed":true}));
                let (position, _) = Self::positions(app, window, cx, 2, 3, false)?;
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::DownCount(position, 2),
                        native_probe_input::MouseEvent::UpCount(position, 2),
                    ],
                )?;
                self.started = Instant::now();
            }
            32 => {
                if self.started.elapsed() < Duration::from_millis(250) {
                    return Ok(false);
                }
                Self::dispatch_keys(window, cx, vec!["x"]);
                self.started = Instant::now();
            }
            33 => {
                if self.started.elapsed() < Duration::from_millis(250) {
                    return Ok(false);
                }
                ensure!(
                    app.value(crate::InputKey::Question, cx) == "x",
                    "typing did not replace the double-click selection"
                );
                cases.push(json!({"case":"typing replaces the entire double-click selection","passed":true}));
                app.handle(Action::Assistant, window, cx);
            }
            34 => {
                window.focus(&app.focus, cx);
                window.resize(size(px(1600.), px(900.)));
                app.open_assistant(window, cx);
                self.started = Instant::now();
            }
            35 => {
                if f32::from(window.viewport_size().width) < 1595.
                    || self.started.elapsed() < Duration::from_millis(300)
                    || app.chat.is_loading()
                {
                    return Ok(false);
                }
                Self::draw(window, cx);
                ensure!(
                    app.assistant_open
                        && app.assistant_embedded
                        && app.assistant_columns == 2
                        && app.assistant_width >= clarora_gpui::assistant::MIN_COLUMN,
                    "wide window did not place assistant in its own column: open={} embedded={} width={}",
                    app.assistant_open,
                    app.assistant_embedded,
                    app.assistant_width
                );
                cases.push(json!({"case":"wide window lays assistant and learning area side by side","passed":true,"width":app.assistant_width}));
                window.resize(size(px(900.), px(700.)));
                self.started = Instant::now();
            }
            36 => {
                if f32::from(window.viewport_size().width) > 902.
                    || self.started.elapsed() < Duration::from_millis(300)
                {
                    return Ok(false);
                }
                Self::draw(window, cx);
                ensure!(
                    app.assistant_open
                        && !app.assistant_embedded
                        && app.assistant_page_mode
                        && app.assistant_columns == 1
                        && app.assistant_width >= clarora_gpui::assistant::MIN_COLUMN,
                    "narrow window did not switch to the learning/assistant view: open={} embedded={} width={}",
                    app.assistant_open,
                    app.assistant_embedded,
                    app.assistant_width
                );
                cases.push(json!({"case":"narrow window keeps assistant as a reversible overlay","passed":true,"width":app.assistant_width}));
                app.handle(Action::Assistant, window, cx);
                ensure!(
                    !app.assistant_open && window.focused(cx) == Some(app.focus.clone()),
                    "closing assistant did not return keyboard focus to the learning area"
                );
                cases.push(
                    json!({"case":"closing assistant restores the learning focus","passed":true}),
                );
                window.resize(self.original_viewport);
                self.started = Instant::now();
            }
            37 => {
                if f32::from(window.viewport_size().width - self.original_viewport.width).abs() > 2.
                    || self.started.elapsed() < Duration::from_millis(200)
                {
                    return Ok(false);
                }
                app.open_assistant(window, cx);
                app.assistant.settle_slide(true);
                cx.notify();
                self.started = Instant::now();
            }
            38 => {
                if app.chat.is_loading() || self.started.elapsed() < Duration::from_millis(300) {
                    return Ok(false);
                }
                app.chat.id = "assistant-copy-menu-probe".into();
                app.chat.history = vec![json!({"role":"assistant","content":REPLY})];
                app.assistant.offer = None;
                app.assistant.expanded_turn = None;
                app.sync_assistant_history(cx);
                cx.notify();
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            39 => {
                if self.started.elapsed() < Duration::from_millis(200) {
                    return Ok(false);
                }
                let (start, end) = match Self::reply_selection_points(app, window, cx) {
                    Ok(points) => points,
                    Err(_) if self.started.elapsed() < Duration::from_secs(2) => {
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    Err(error) => return Err(error),
                };
                self.reply_end = end;
                native_probe_input::send(
                    window,
                    cx,
                    vec![native_probe_input::MouseEvent::Down(start)],
                )?;
                self.started = Instant::now();
            }
            40 => {
                if self.started.elapsed() < Duration::from_millis(200) {
                    return Ok(false);
                }
                Self::draw(window, cx);
            }
            41 => {
                let end = self.reply_end;
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Drag(end),
                        native_probe_input::MouseEvent::Up(end),
                    ],
                )?;
                self.started = Instant::now();
            }
            42 => {
                let selected = TextSelection::selected_text(window, cx).trim().to_string();
                if selected.is_empty() && self.started.elapsed() < Duration::from_secs(2) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    !selected.is_empty() && REPLY.contains(&selected),
                    "assistant reply drag selection was unavailable for right-click copy: {selected:?}"
                );
                self.context_menu_selected = selected;
                let position = self.reply_end;
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::RightDown(position),
                        native_probe_input::MouseEvent::RightUp(position),
                    ],
                )?;
                self.started = Instant::now();
            }
            43 => {
                let menu_open = window
                    .context_stack()
                    .iter()
                    .any(|context| context.contains("PopupMenu"));
                if !menu_open && self.started.elapsed() < Duration::from_secs(2) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    menu_open,
                    "right-click on a selected assistant reply did not open its copy menu: {:?}",
                    window.context_stack()
                );
                self.clipboard_touched = true;
                Self::dispatch_keys(window, cx, vec!["down", "enter"]);
                self.started = Instant::now();
            }
            44 => {
                let copied = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .unwrap_or_default();
                if copied.trim() != self.context_menu_selected
                    && self.started.elapsed() < Duration::from_secs(2)
                {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    copied.trim() == self.context_menu_selected,
                    "right-click copy menu wrote wrong assistant selection: copied={copied:?}, expected={:?}",
                    self.context_menu_selected
                );
                cases.push(json!({
                    "case": "right-click copies selected assistant reply text",
                    "passed": true,
                    "characters": copied.trim().chars().count()
                }));
                self.restore_clipboard(cx);
                app.chat.id = "assistant-conversation-copy-probe".into();
                app.chat.history = vec![
                    json!({"role":"assistant","content":REPLY}),
                    json!({"role":"assistant","content":REPLY_SECOND}),
                ];
                app.assistant.offer = None;
                app.assistant.expanded_turn = None;
                app.sync_assistant_history(cx);
                cx.notify();
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            45 => {
                if self.started.elapsed() < Duration::from_millis(250) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let controls = app
                    .assistant
                    .history_view
                    .as_ref()
                    .context("assistant history view missing")?
                    .read(cx)
                    .mode_bounds()
                    .context("view mode controls not laid out")?;
                let at = controls[1].center();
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
            46 => {
                if self.started.elapsed() < Duration::from_millis(250) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let (start, end) = match Self::conversation_reply_selection_points(app, cx, 2) {
                    Ok(points) => points,
                    Err(_) if self.started.elapsed() < Duration::from_secs(2) => {
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    Err(error) => return Err(error),
                };
                ensure!(
                    app.assistant.conversation_list.item_count() >= 2,
                    "conversation mode did not render both assistant turns"
                );
                self.reply_end = end;
                native_probe_input::send(
                    window,
                    cx,
                    vec![native_probe_input::MouseEvent::Down(start)],
                )?;
                self.started = Instant::now();
            }
            47 => {
                if self.started.elapsed() < Duration::from_millis(200) {
                    return Ok(false);
                }
                Self::draw(window, cx);
            }
            48 => {
                let end = self.reply_end;
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Drag(end),
                        native_probe_input::MouseEvent::Up(end),
                    ],
                )?;
                self.started = Instant::now();
            }
            49 => {
                let selected = TextSelection::selected_text(window, cx).trim().to_string();
                if selected.is_empty() && self.started.elapsed() < Duration::from_secs(2) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    !selected.is_empty() && REPLY_SECOND.contains(&selected),
                    "conversation reply drag selection was unavailable for right-click copy: {selected:?}"
                );
                self.context_menu_selected = selected;
                let position = self.reply_end;
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::RightDown(position),
                        native_probe_input::MouseEvent::RightUp(position),
                    ],
                )?;
                self.started = Instant::now();
            }
            50 => {
                let menu_open = window
                    .context_stack()
                    .iter()
                    .any(|context| context.contains("PopupMenu"));
                if !menu_open && self.started.elapsed() < Duration::from_secs(2) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    menu_open,
                    "right-click in conversation mode did not open the reply copy menu: {:?}",
                    window.context_stack()
                );
                self.clipboard_touched = true;
                Self::dispatch_keys(window, cx, vec!["down", "enter"]);
                self.started = Instant::now();
            }
            51 => {
                let copied = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .unwrap_or_default();
                if copied.trim() != self.context_menu_selected
                    && self.started.elapsed() < Duration::from_secs(2)
                {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    copied.trim() == self.context_menu_selected,
                    "conversation right-click copy wrote wrong selected text: copied={copied:?}, expected={:?}",
                    self.context_menu_selected
                );
                cases.push(json!({
                    "case": "right-click copies selected assistant reply text in conversation mode",
                    "passed": true,
                    "characters": copied.trim().chars().count()
                }));
                self.restore_clipboard(cx);
                self.started = Instant::now();
            }
            52 => {
                let menu_open = window
                    .context_stack()
                    .iter()
                    .any(|context| context.contains("PopupMenu"));
                if menu_open || self.started.elapsed() < Duration::from_millis(180) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let position = self.reply_end;
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::RightDown(position),
                        native_probe_input::MouseEvent::RightUp(position),
                    ],
                )?;
                self.started = Instant::now();
            }
            53 => {
                let menu_open = window
                    .context_stack()
                    .iter()
                    .any(|context| context.contains("PopupMenu"));
                if !menu_open && self.started.elapsed() < Duration::from_secs(2) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    menu_open,
                    "second right-click in conversation mode did not open the copy menu: {:?}",
                    window.context_stack()
                );
                self.clipboard_touched = true;
                Self::dispatch_keys(window, cx, vec!["down", "down", "enter"]);
                self.started = Instant::now();
            }
            54 => {
                let copied = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .unwrap_or_default();
                if copied.trim() != REPLY_SECOND && self.started.elapsed() < Duration::from_secs(2)
                {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    copied.trim() == REPLY_SECOND,
                    "conversation copy-whole-answer menu item wrote wrong text: copied={copied:?}"
                );
                cases.push(json!({
                    "case": "right-click copies the full assistant reply in conversation mode",
                    "passed": true,
                    "characters": copied.trim().chars().count()
                }));
                self.restore_clipboard(cx);
                self.started = Instant::now();
            }
            55 => {
                let menu_open = window
                    .context_stack()
                    .iter()
                    .any(|context| context.contains("PopupMenu"));
                if menu_open || self.started.elapsed() < Duration::from_millis(180) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                TextSelection::clear(window, cx);
                let position = self.reply_end;
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::RightDown(position),
                        native_probe_input::MouseEvent::RightUp(position),
                    ],
                )?;
                self.started = Instant::now();
            }
            56 => {
                let menu_open = window
                    .context_stack()
                    .iter()
                    .any(|context| context.contains("PopupMenu"));
                if !menu_open && self.started.elapsed() < Duration::from_secs(2) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    menu_open,
                    "right-click without a selection did not open the copy menu: {:?}",
                    window.context_stack()
                );
                self.clipboard_touched = true;
                Self::dispatch_keys(window, cx, vec!["down", "enter"]);
                self.started = Instant::now();
            }
            57 => {
                let copied = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .unwrap_or_default();
                if copied.trim() != REPLY_SECOND && self.started.elapsed() < Duration::from_secs(2)
                {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    copied.trim() == REPLY_SECOND,
                    "copy-selected menu item was not disabled without a selection: copied={copied:?}, expected full answer"
                );
                cases.push(json!({
                    "case": "right-click copy menu keeps selected-text copy disabled without selection",
                    "passed": true,
                    "characters": copied.trim().chars().count()
                }));
                self.restore_clipboard(cx);
                TextSelection::clear(window, cx);
                app.set(crate::InputKey::Question, "", window, cx);
                app.chat.id = "assistant-table-copy-probe".into();
                app.chat.history = vec![
                    json!({"role":"user","content":"列出两个搭配"}),
                    json!({"role":"assistant","content":TABLE_REPLY}),
                ];
                app.assistant.offer = None;
                app.assistant.expanded_turn = None;
                app.sync_assistant_history(cx);
                cx.notify();
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            58 => {
                if self.started.elapsed() < Duration::from_millis(250) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let bounds = app
                    .assistant
                    .history_view
                    .as_ref()
                    .context("assistant history view missing for table copy probe")?
                    .read(cx)
                    .answer_bounds();
                let Some(bounds) = bounds.filter(|bounds| bounds.size.height > px(60.)) else {
                    if self.started.elapsed() < Duration::from_secs(3) {
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "table answer bounds unavailable for cell selection: {:?}",
                        bounds
                    );
                };
                let start = point(
                    bounds.left() + px(15.),
                    bounds.top() + bounds.size.height * 0.50,
                );
                let end = point(
                    bounds.right() - px(24.),
                    bounds.top() + bounds.size.height * 0.85,
                );
                self.reply_end = end;
                native_probe_input::send(
                    window,
                    cx,
                    vec![native_probe_input::MouseEvent::Down(start)],
                )?;
                self.started = Instant::now();
            }
            59 => {
                if self.started.elapsed() < Duration::from_millis(200) {
                    return Ok(false);
                }
                Self::draw(window, cx);
            }
            60 => {
                let end = self.reply_end;
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Drag(end),
                        native_probe_input::MouseEvent::Up(end),
                    ],
                )?;
                self.started = Instant::now();
            }
            61 => {
                let selected = TextSelection::selected_text(window, cx).trim().to_string();
                if selected.is_empty() && self.started.elapsed() < Duration::from_secs(2) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    !selected.is_empty()
                        && TABLE_COPY_PARTS.iter().all(|part| selected.contains(part)),
                    "table drag did not select two rows across cells: selected={selected:?}"
                );
                ensure!(
                    !selected.contains("英文搭配") && !selected.contains("中文释义"),
                    "table drag unexpectedly included the header row: selected={selected:?}"
                );
                observations.push(json!({
                    "assistant_table_selection": selected,
                }));
                self.context_menu_selected = selected;
                let position = self.reply_end;
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::RightDown(position),
                        native_probe_input::MouseEvent::RightUp(position),
                    ],
                )?;
                self.started = Instant::now();
            }
            62 => {
                let menu_open = window
                    .context_stack()
                    .iter()
                    .any(|context| context.contains("PopupMenu"));
                if !menu_open && self.started.elapsed() < Duration::from_secs(2) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    menu_open,
                    "right-click after cross-cell table selection did not open copy menu: {:?}",
                    window.context_stack()
                );
                self.clipboard_touched = true;
                Self::dispatch_keys(window, cx, vec!["down", "enter"]);
                self.started = Instant::now();
            }
            63 => {
                let copied = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .unwrap_or_default();
                if copied.trim() != self.context_menu_selected
                    && self.started.elapsed() < Duration::from_secs(2)
                {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    copied.trim() == self.context_menu_selected
                        && TABLE_COPY_PARTS.iter().all(|part| copied.contains(part)),
                    "cross-cell table copy wrote wrong text: copied={copied:?}, expected={:?}",
                    self.context_menu_selected
                );
                cases.push(json!({
                    "case": "table drag selection copies two rows across cells",
                    "passed": true,
                    "characters": copied.trim().chars().count()
                }));
                self.restore_clipboard(cx);
                TextSelection::clear(window, cx);
                app.chat.history.clear();
                app.assistant.offer = None;
                if app.assistant_open {
                    app.handle(Action::Assistant, window, cx);
                    app.assistant.settle_slide(false);
                    cx.notify();
                }
                return Ok(true);
            }
            _ => unreachable!(),
        }
        self.stage += 1;
        Ok(false)
    }
}
