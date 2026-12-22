//! Real audio screen → native pointer selection → OS clipboard / explicit AI quote.
use crate::*;
use std::ops::Range;
use subtitle_text_ui::Surface;

pub(crate) struct Flow {
    stage: u8,
    started: Instant,
    clipboard: Option<Option<ClipboardItem>>,
    show_current: bool,
    position: f64,
    expected: String,
    last_observation: Value,
    focus_drawn: bool,
    word_request: u64,
}
impl Flow {
    pub fn new() -> Self {
        Self {
            stage: 0,
            started: Instant::now(),
            clipboard: None,
            show_current: false,
            position: 0.,
            expected: String::new(),
            last_observation: Value::Null,
            focus_drawn: false,
            word_request: 0,
        }
    }
    pub(crate) fn cleanup(&mut self, cx: &mut App) {
        if let Some(previous) = self.clipboard.take() {
            cx.write_to_clipboard(
                previous.unwrap_or_else(|| ClipboardItem::new_string(String::new())),
            );
        }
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
    fn points(
        app: &AppView,
        surface: Surface,
        range: Range<usize>,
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
                        "audio selection start {} not painted; visible {visible:?}; fragments {:?}",
                        range.start,
                        state.probe_fragments(surface)
                    )
                })?,
            state
                .probe_point(surface, range.end, visible)
                .context("audio selection end not painted")?,
        ))
    }
    fn drag(
        &mut self,
        app: &AppView,
        surface: Surface,
        range: Range<usize>,
        window: &Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        let doc = Self::document(app);
        self.expected = doc.text[range.clone()].into();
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
        Ok(())
    }
    fn double_click_word(
        &mut self,
        app: &AppView,
        surface: Surface,
        window: &Window,
        cx: &mut Context<AppView>,
        observations: &mut Vec<Value>,
    ) -> Result<()> {
        let doc = Self::document(app);
        let start = doc
            .text
            .find("illustrates,")
            .context("missing punctuated word fixture")?;
        let offset = start + 4;
        let (position, _) = Self::points(app, surface, offset..offset + 1)?;
        self.expected = "illustrates".into();
        self.position = app.media.snapshot.position;
        observations.push(json!({
            "event": "native audio subtitle double click",
            "surface": if surface == Surface::Focus { "current-card" } else { "transcript" },
            "input": if surface == Surface::Focus {
                "AppKit full double click: Down1/Up1/Down2/Up2"
            } else {
                "AppKit second click: Down2/Up2"
            },
            "click_counts": if surface == Surface::Focus { vec![1, 1, 2, 2] } else { vec![2, 2] },
            "click_count": 2, "offset": offset,
            "click": [f32::from(position.x), f32::from(position.y)],
            "expected": self.expected, "fixture": doc.text,
            "position": self.position, "paused": app.media.snapshot.paused,
            "mode": app.audio.repeat_mode.index(),
        }));
        let mut events = vec![];
        if surface == Surface::Focus {
            events.push(native_probe_input::MouseEvent::DownCount(position, 1));
            events.push(native_probe_input::MouseEvent::UpCount(position, 1));
        }
        events.push(native_probe_input::MouseEvent::DownCount(position, 2));
        events.push(native_probe_input::MouseEvent::UpCount(position, 2));
        native_probe_input::send(window, cx, events)
    }
    fn copy_shortcut(window: &Window, cx: &mut Context<AppView>) {
        let handle = window.window_handle();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                window.dispatch_keystroke(
                    Keystroke::parse(if cfg!(target_os = "macos") {
                        "cmd-c"
                    } else {
                        "ctrl-c"
                    })
                    .unwrap(),
                    cx,
                );
            });
        });
    }
    fn dispatch_keys(window: &Window, cx: &mut Context<AppView>, keys: Vec<&'static str>) {
        let handle = window.window_handle();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                for key in keys {
                    window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
                }
                window.draw(cx).clear(cx);
            });
        });
    }
    fn word_times(app: &AppView, cue: usize, first: &str, last: &str) -> Result<(f64, f64)> {
        let words = clarora_gpui::subtitles::words(
            app.audio
                .cues
                .get(cue)
                .context("missing clip cue fixture")?,
        );
        let start = words
            .iter()
            .find(|word| word.text == first)
            .with_context(|| format!("missing first clip word {first:?}"))?
            .start;
        let end = words
            .iter()
            .rev()
            .find(|word| word.text == last)
            .with_context(|| format!("missing last clip word {last:?}"))?
            .end;
        Ok((start, end))
    }
    fn click_offer(
        app: &AppView,
        ai: bool,
        window: &Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        let (_, position) = app
            .assistant
            .offer
            .as_ref()
            .context("no selection action bar")?;
        // Public selection toolbar contract: two equal buttons in a 232 × 44 card.
        let left = position
            .x
            .min(window.viewport_size().width - px(240.))
            .max(px(8.));
        let top = (position.y + px(12.))
            .min(window.viewport_size().height - px(52.))
            .max(px(8.));
        let p = point(left + px(if ai { 174. } else { 58. }), top + px(22.));
        Self::draw(window, cx);
        native_probe_input::send(
            window,
            cx,
            vec![
                native_probe_input::MouseEvent::Down(p),
                native_probe_input::MouseEvent::Up(p),
            ],
        )
    }
    fn selected(&self, app: &AppView) -> Result<()> {
        ensure!(
            app.subtitle_text.borrow().selection_text() == self.expected,
            "audio drag did not select exact text: expected {:?}, got {:?}",
            self.expected,
            app.subtitle_text.borrow().selection_text()
        );
        ensure!(
            app.assistant
                .offer
                .as_ref()
                .is_some_and(|(r, _)| r.text == self.expected),
            "audio selection did not offer the same text to AI"
        );
        ensure!(
            app.audio.repeat_mode == PlaybackMode::SentenceThree
                && app.media.snapshot.paused
                && (app.media.snapshot.position - self.position).abs() < 0.15,
            "drag changed playback position or three-repeat mode"
        );
        Ok(())
    }
    fn copy_full(app: &AppView, window: &Window, cx: &mut Context<AppView>) -> Result<()> {
        let bounds = app
            .subtitle_text
            .borrow()
            .probe_audio_copy
            .context("no visible full-transcript copy button in subtitle tools")?;
        let p = bounds.center();
        native_probe_input::send(
            window,
            cx,
            vec![
                native_probe_input::MouseEvent::Down(p),
                native_probe_input::MouseEvent::Up(p),
            ],
        )
    }
    fn assert_quote(&self, app: &AppView) -> Result<()> {
        let transcript = app
            .audio
            .cues
            .iter()
            .map(|cue| cue.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        ensure!(
            app.assistant_open
                && app.assistant.references.len() == 2
                && app.assistant.references[0].text == self.expected
                && app.assistant.references[1].text == transcript,
            "audio selection and full transcript were not attached exactly"
        );
        ensure!(
            !app.tasks.foreground.is_running() && !app.chat.running,
            "quoting audio sent an unsolicited AI request"
        );
        Ok(())
    }
    pub fn step(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
        cases: &mut Vec<Value>,
        observations: &mut Vec<Value>,
    ) -> Result<bool> {
        let observed = json!({"audio_selection_stage":self.stage,"audio":app.audio.current_id,"cues":app.audio.cues.iter().map(|c|c.text.clone()).collect::<Vec<_>>(),"restore_pending":app.loads.restore_pending,"position":app.media.snapshot.position,"paused":app.media.snapshot.paused,"mode":app.audio.repeat_mode.index()});
        if observed != self.last_observation {
            observations.push(observed.clone());
            self.last_observation = observed;
        }
        let result = self.advance(app, window, cx, cases, observations);
        if result.is_err() || matches!(result, Ok(true)) {
            self.cleanup(cx);
        }
        result
    }
    fn advance(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
        cases: &mut Vec<Value>,
        observations: &mut Vec<Value>,
    ) -> Result<bool> {
        if self.stage > 1 && self.started.elapsed() < Duration::from_millis(250) {
            return Ok(false);
        }
        match self.stage {
            0 => {
                self.clipboard = Some(cx.read_from_clipboard());
                self.show_current = app.audio.show_current;
                if app.assistant_open {
                    app.handle(Action::Assistant, window, cx);
                }
                app.handle(Action::Page("listening".into()), window, cx);
                app.handle(Action::Audio("selection-audio".into()), window, cx);
                ensure!(
                    app.audio.current_id == "selection-audio",
                    "could not select fixture audio; status={}, page={}, available={:?}",
                    app.status,
                    app.page,
                    app.audio
                        .audios
                        .iter()
                        .map(|r| text(r, "id"))
                        .collect::<Vec<_>>()
                );
            }
            1 => {
                if app.audio.current_id != "selection-audio"
                    || app.loads.restore_pending
                    || app.audio.cues.len() != 2
                    || !app.audio.cues[0].text.starts_with("When is")
                {
                    return Ok(false);
                }
                if !app.audio.show_current {
                    app.handle(Action::AudioCurrent, window, cx);
                }
                app.handle(Action::AudioRepeat(6), window, cx);
                app.media.player.set("pause", "yes");
                app.media.player.command(["seek", "0.4", "absolute+exact"]);
                Self::draw(window, cx);
            }
            2 => {
                if !app.media.snapshot.paused
                    || !(0.29..0.81).contains(&app.media.snapshot.position)
                {
                    return Ok(false);
                }
                if !self.focus_drawn {
                    self.focus_drawn = true;
                    Self::draw(window, cx);
                    self.started = Instant::now();
                    return Ok(false);
                }
                self.position = app.media.snapshot.position;
                self.drag(app, Surface::Focus, 5..17, window, cx)?;
            }
            3 => {
                observations.push(json!({"audio_selection_surface":"current-card","expected":self.expected,"selected":app.subtitle_text.borrow().selection_text(),"offer":app.assistant.offer.as_ref().map(|(r,_)|r.text.clone())}));
                self.selected(app)?;
                cases.push(json!({"case":"audio current card drag selects words without seeking or leaving triple repeat","passed":true}));
                Self::click_offer(app, false, window, cx)?;
            }
            4 => {
                ensure!(
                    cx.read_from_clipboard().and_then(|v| v.text()).as_deref()
                        == Some(self.expected.as_str()),
                    "audio selection popup did not copy selected text"
                );
                cases.push(json!({"case":"audio selection floating copy button writes exact OS clipboard text","passed":true}));
                self.drag(app, Surface::Focus, 5..17, window, cx)?;
            }
            5 => {
                self.selected(app)?;
                Self::click_offer(app, true, window, cx)?;
            }
            6 => {
                self.assert_quote(app)?;
                cases.push(json!({"case":"audio current card ask AI attaches selected words and full context without sending","passed":true}));
                app.handle(Action::AssistantRemove(1), window, cx);
                app.handle(Action::AssistantRemove(0), window, cx);
                app.handle(Action::Assistant, window, cx);
                if app.audio.show_current {
                    app.handle(Action::AudioCurrent, window, cx);
                }
                Self::draw(window, cx);
            }
            7 => {
                let doc = Self::document(app);
                self.drag(
                    app,
                    Surface::Audio,
                    12..doc.cues[1].translation.end,
                    window,
                    cx,
                )?;
            }
            8 => {
                self.selected(app)?;
                observations
                    .push(json!({"audio_selection_surface":"transcript","selected":self.expected}));
                cases.push(json!({"case":"audio transcript selects across cues Chinese and emoji exactly","passed":true}));
                Self::copy_shortcut(window, cx);
            }
            9 => {
                ensure!(
                    cx.read_from_clipboard().and_then(|v| v.text()).as_deref()
                        == Some(self.expected.as_str()),
                    "audio transcript shortcut copied wrong text"
                );
                cases.push(json!({"case":"audio subtitle native keyboard copy preserves bilingual cross-cue selection","passed":true}));
                Self::click_offer(app, true, window, cx)?;
            }
            10 => {
                self.assert_quote(app)?;
                cases.push(json!({"case":"audio transcript ask AI preserves exact multilingual selection","passed":true}));
                app.handle(Action::Assistant, window, cx);
                app.chat.history.push(json!({
                    "role": "user",
                    "content": "切换盲听前的旧问题",
                    "references": [{
                        "text": format!("HIDDEN-FULL-TRANSCRIPT-{}", self.expected),
                        "kind": "transcript_background",
                        "source": "audio"
                    }]
                }));
                app.handle(Action::AudioBlind(true), window, cx);
                Self::draw(window, cx);
            }
            11 => {
                ensure!(
                    !app.has_subtitle_selection()
                        && app.assistant.offer.is_none()
                        && app.subtitle_text.borrow().probe_audio_bounds().is_empty(),
                    "blind listening leaked prior subtitle selection"
                );
                cases.push(json!({"case":"audio blind mode clears selection and offers no hidden subtitle quote","passed":true}));
                let cleaned = app.outbound_chat_history();
                let outbound = serde_json::to_string(&clarora_gpui::assistant::messages(
                    "盲听问题",
                    &app.assistant.references,
                    &cleaned,
                )?)?;
                ensure!(
                    cleaned.iter().all(|turn| turn.get("references").is_none())
                        && !outbound.contains("HIDDEN-FULL-TRANSCRIPT"),
                    "盲听发送历史仍包含切换前的隐藏全文引用"
                );
                cases.push(json!({"case":"blind listening strips hidden transcript references from outbound history","passed":true}));
                if !app.assistant_open {
                    app.handle(Action::Assistant, window, cx);
                }
                app.handle(Action::AssistantCurrent, window, cx);
                ensure!(
                    app.assistant.references.is_empty(),
                    "盲听隐藏态仍自动引用了未揭晓字幕"
                );
                let cue = app.audio.cues.first().cloned().context("缺少测试字幕")?;
                let expected = cue.text.clone();
                app.audio.blind.revealed =
                    Some(clarora_gpui::blind_listening::Revealed { cue, sparse: false });
                app.handle(Action::AssistantCurrent, window, cx);
                ensure!(
                    app.assistant.references.iter().any(|reference| {
                        reference.kind == clarora_gpui::assistant::ReferenceKind::SelectedSubtitle
                            && reference.text.contains(&expected)
                    }),
                    "盲听揭晓后引用区没有原文"
                );
                ensure!(!app.assistant.expanded, "盲听揭晓后应默认收起原文卡片");
                let final_messages = clarora_gpui::assistant::messages(
                    "盲听问题",
                    &app.assistant.references,
                    &cleaned,
                )?;
                let final_payload = final_messages
                    .iter()
                    .filter_map(|message| message["content"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                let hidden_next = app.audio.cues.get(1).map(|cue| cue.text.clone());
                ensure!(
                    final_payload.contains(&expected)
                        && !final_payload.contains("HIDDEN-FULL-TRANSCRIPT")
                        && hidden_next
                            .as_deref()
                            .is_none_or(|text| !final_payload.contains(text)),
                    "盲听最终负载没有只保留揭晓后的单句引用"
                );
                cases.push(json!({"case":"blind listening quotes only the revealed sentence without unfolding the original","passed":true}));
                while !app.assistant.references.is_empty() {
                    app.handle(Action::AssistantRemove(0), window, cx);
                }
                if app.assistant_open {
                    app.handle(Action::Assistant, window, cx);
                }
                app.handle(Action::AudioBlind(false), window, cx);
                app.handle(Action::Audio("repeat-other".into()), window, cx);
                self.focus_drawn = false;
            }
            12 => {
                if app.audio.current_id != "repeat-other"
                    || app.loads.restore_pending
                    || !app
                        .audio
                        .cues
                        .first()
                        .is_some_and(|c| c.text.starts_with("Alpha"))
                {
                    return Ok(false);
                }
                if !self.focus_drawn {
                    self.focus_drawn = true;
                    app.media.player.set("pause", "yes");
                    Self::draw(window, cx);
                    self.started = Instant::now();
                    return Ok(false);
                }
                ensure!(
                    !app.has_subtitle_selection() && app.assistant.offer.is_none(),
                    "switch audio retained selection"
                );
                let doc = Self::document(app);
                let (start, _) = Self::points(
                    app,
                    Surface::Audio,
                    doc.cues[1].original.start..doc.cues[1].original.start + 1,
                )?;
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(start),
                        native_probe_input::MouseEvent::Up(start),
                    ],
                )?;
            }
            13 => {
                if app
                    .media
                    .session
                    .audio_sentence()
                    .is_none_or(|s| s.index != 1)
                {
                    return Ok(false);
                }
                ensure!(
                    app.audio.repeat_mode == PlaybackMode::SentenceThree
                        && !app.has_subtitle_selection(),
                    "single click stopped selecting a sentence or changed repeat mode"
                );
                cases.push(json!({"case":"audio subtitle single click still seeks and retains triple repeat","passed":true}));
                app.handle(Action::Audio("repeat-audio".into()), window, cx);
                app.media.player.set("pause", "yes");
            }
            14 => {
                if app.audio.current_id != "repeat-audio"
                    || app.loads.restore_pending
                    || !app.media.snapshot.paused
                {
                    return Ok(false);
                }
                if app.audio.show_current != self.show_current {
                    app.handle(Action::AudioCurrent, window, cx);
                }
                app.subtitle_text.borrow_mut().clear();
                app.handle(Action::Audio("selection-audio".into()), window, cx);
                self.focus_drawn = false;
            }
            15 => {
                if app.audio.current_id != "selection-audio"
                    || app.loads.restore_pending
                    || app.audio.cues.len() != 2
                {
                    return Ok(false);
                }
                app.media.player.set("pause", "yes");
                Self::draw(window, cx);
            }
            16 => {
                if !app.media.snapshot.paused {
                    return Ok(false);
                }
                self.position = app.media.snapshot.position;
                Self::copy_full(app, window, cx)?;
            }
            17 => {
                let expected = "When is the train leaving?\n火车🌱什么时候出发？\nWhy did you leave?\n你为什么离开？";
                let actual = cx
                    .read_from_clipboard()
                    .and_then(|v| v.text())
                    .unwrap_or_default();
                ensure!(
                    actual == expected,
                    "full audio copy omitted or added text: {actual:?}"
                );
                ensure!(
                    app.media.snapshot.paused
                        && app.audio.repeat_mode == PlaybackMode::SentenceThree
                        && (app.media.snapshot.position - self.position).abs() < 0.15,
                    "full copy changed audio playback"
                );
                fs::write(app.lib.root.join("audio-transcript-copied.txt"), &actual)?;
                observations.push(json!({"full_audio_copy":actual,"button_bounds":format!("{:?}",app.subtitle_text.borrow().probe_audio_copy),"paused":app.media.snapshot.paused,"mode":app.audio.repeat_mode.index()}));
                cases.push(json!({"case":"visible audio copy full button copies complete bilingual transcript without changing playback","passed":true}));
                app.handle(Action::Audio("repeat-other".into()), window, cx);
                self.focus_drawn = false;
            }
            18 => {
                if app.audio.current_id != "repeat-other"
                    || app.loads.restore_pending
                    || app.audio.cues.len() != 3
                {
                    return Ok(false);
                }
                if !self.focus_drawn {
                    self.focus_drawn = true;
                    app.media.player.set("pause", "yes");
                    Self::draw(window, cx);
                    self.started = Instant::now();
                    return Ok(false);
                }
                Self::copy_full(app, window, cx)?;
            }
            19 => {
                let expected = "Alpha sentence.\nBeta sentence.\nGamma sentence.";
                ensure!(
                    cx.read_from_clipboard().and_then(|v| v.text()).as_deref() == Some(expected),
                    "copy full retained the previous audio"
                );
                cases.push(json!({"case":"audio copy full follows the newly selected audio","passed":true}));
                app.handle(
                    Action::AudioCopySubtitle("selection-audio".into(), None),
                    window,
                    cx,
                );
                ensure!(
                    cx.read_from_clipboard().and_then(|v| v.text()).as_deref() == Some(expected),
                    "stale audio copy replaced the clipboard"
                );
                cases.push(json!({"case":"stale audio full copy action cannot copy old material","passed":true}));
                app.handle(Action::AudioBlind(true), window, cx);
                Self::draw(window, cx);
            }
            20 => {
                ensure!(
                    app.subtitle_text.borrow().probe_audio_copy.is_none(),
                    "full copy button exposed during blind listening"
                );
                app.handle(
                    Action::AudioCopySubtitle(app.audio.current_id.clone(), None),
                    window,
                    cx,
                );
                ensure!(
                    cx.read_from_clipboard().and_then(|v| v.text()).as_deref()
                        == Some("Alpha sentence.\nBeta sentence.\nGamma sentence."),
                    "blind mode exposed the full transcript"
                );
                cases.push(json!({"case":"blind listening hides and blocks full audio copy","passed":true}));
                app.handle(Action::AudioBlind(false), window, cx);
                app.handle(Action::Audio("repeat-audio".into()), window, cx);
                app.media.player.set("pause", "yes");
            }
            21 => {
                if app.audio.current_id != "repeat-audio"
                    || app.loads.restore_pending
                    || !app.media.snapshot.paused
                {
                    return Ok(false);
                }
                let subtitle = app.lib.root.join("media/word-double-click.srt");
                fs::write(
                    &subtitle,
                    "1\n00:00:00,300 --> 00:00:00,800\nThis illustrates, punctuation.\n",
                )?;
                app.lib.put("listening_audios", json!({
                    "id": "word-double-click-audio", "practice_id": "probe-group-a",
                    "name": "Punctuated word double click fixture",
                    "audio_uri": app.lib.root.join("media/repeat.wav"), "subtitle_uri": subtitle,
                }))?;
                app.refresh();
            }
            22 => {
                if !app
                    .audio
                    .audios
                    .iter()
                    .any(|row| text(row, "id") == "word-double-click-audio")
                {
                    return Ok(false);
                }
                app.handle(Action::Audio("word-double-click-audio".into()), window, cx);
                if !app.audio.show_current {
                    app.handle(Action::AudioCurrent, window, cx);
                }
            }
            23 => {
                if app.audio.current_id != "word-double-click-audio"
                    || app.loads.restore_pending
                    || app.audio.cues.len() != 1
                    || app.audio.cues[0].text != "This illustrates, punctuation."
                {
                    return Ok(false);
                }
                app.media.player.set("pause", "yes");
                app.media.player.command(["seek", "0.4", "absolute+exact"]);
                self.focus_drawn = false;
            }
            24 => {
                if !app.media.snapshot.paused || (app.media.snapshot.position - 0.4).abs() > 0.05 {
                    return Ok(false);
                }
                if !self.focus_drawn {
                    self.focus_drawn = true;
                    Self::draw(window, cx);
                    return Ok(false);
                }
                self.double_click_word(app, Surface::Focus, window, cx, observations)?;
            }
            25 | 28 => {
                observations.push(json!({
                    "event": "native word double click result", "audio_selection_stage": self.stage,
                    "expected": self.expected, "selected": app.subtitle_text.borrow().selection_text(),
                    "offer": app.assistant.offer.as_ref().map(|(r, _)| r.text.clone()),
                    "position": app.media.snapshot.position, "paused": app.media.snapshot.paused,
                    "mode": app.audio.repeat_mode.index(),
                }));
                self.selected(app)?;
                if self.stage == 25 {
                    cases.push(json!({"case":"audio current card native double click selects a word without punctuation","passed":true}));
                    Self::click_offer(app, false, window, cx)?;
                } else {
                    cases.push(json!({"case":"audio transcript native double click selects a word without punctuation","passed":true}));
                    Self::copy_shortcut(window, cx);
                }
            }
            26 | 29 => {
                let copied = cx
                    .read_from_clipboard()
                    .and_then(|v| v.text())
                    .unwrap_or_default();
                ensure!(
                    copied == "illustrates",
                    "double-clicked word copied wrong text: {copied:?}"
                );
                let name = if self.stage == 26 {
                    "current-card"
                } else {
                    "transcript"
                };
                fs::write(
                    app.lib.root.join(format!("double-click-{name}-copied.txt")),
                    &copied,
                )?;
                observations.push(json!({"event":"double clicked word OS clipboard", "surface":name,"clipboard":copied}));
                if self.stage == 26 {
                    cases.push(json!({"case":"audio current card double clicked word floating copy writes exact OS clipboard text","passed":true}));
                    app.subtitle_text.borrow_mut().clear();
                    app.assistant.offer = None;
                    app.handle(Action::AudioCurrent, window, cx);
                    Self::draw(window, cx);
                } else {
                    cases.push(json!({"case":"audio transcript double clicked word keyboard copy writes exact OS clipboard text","passed":true}));
                    self.word_request = app
                        .media
                        .session
                        .audio_sentence()
                        .context("word double-click sentence request")?
                        .request_id;
                    let doc = Self::document(app);
                    let index = doc
                        .text
                        .find("punctuation.")
                        .context("missing single-click word fixture")?
                        + 4;
                    let (point, _) = Self::points(app, Surface::Audio, index..index + 1)?;
                    observations.push(json!({"event":"native ordinary single click after double-click copy",
                        "click_count":1,"click":[f32::from(point.x),f32::from(point.y)],
                        "previous_request":self.word_request,"position":app.media.snapshot.position}));
                    native_probe_input::send(
                        window,
                        cx,
                        vec![
                            native_probe_input::MouseEvent::DownCount(point, 1),
                            native_probe_input::MouseEvent::UpCount(point, 1),
                        ],
                    )?;
                }
            }
            27 => self.double_click_word(app, Surface::Audio, window, cx, observations)?,
            30 => {
                if app.media.snapshot.paused
                    || app
                        .media
                        .session
                        .audio_sentence()
                        .is_none_or(|session| session.request_id == self.word_request)
                {
                    ensure!(
                        self.started.elapsed() < Duration::from_secs(2),
                        "ordinary subtitle single click after double click did not resume sentence playback"
                    );
                    return Ok(false);
                }
                ensure!(
                    app.audio.repeat_mode == PlaybackMode::SentenceThree
                        && !app.has_subtitle_selection(),
                    "ordinary subtitle single click after double click retained selection or changed mode"
                );
                cases.push(json!({"case":"audio ordinary subtitle single click still seeks after double-click copy","passed":true}));
                observations.push(json!({"event":"native ordinary single click after double-click result",
                    "request":app.media.session.audio_sentence().map(|session|session.request_id),
                    "previous_request":self.word_request,"position":app.media.snapshot.position,
                    "paused":app.media.snapshot.paused,"selected":app.subtitle_text.borrow().selection_text(),
                    "mode":app.audio.repeat_mode.index()}));
                app.handle(Action::Audio("repeat-audio".into()), window, cx);
                app.media.player.set("pause", "yes");
                if app.audio.show_current != self.show_current {
                    app.handle(Action::AudioCurrent, window, cx);
                }
            }
            31 => {
                if app.audio.current_id != "repeat-audio"
                    || app.loads.restore_pending
                    || !app.media.snapshot.paused
                {
                    return Ok(false);
                }
            }
            32 => {
                app.handle(Action::Audio("selection-audio".into()), window, cx);
            }
            33 => {
                if app.audio.current_id != "selection-audio"
                    || app.loads.restore_pending
                    || app.audio.cues.len() != 2
                    || !app.audio.cues[0].text.starts_with("When is")
                    || !app.media.session.is_audio(&app.audio.current_id)
                {
                    ensure!(
                        self.started.elapsed() < Duration::from_secs(5),
                        "selection audio did not load for right-click clip test: id={} cues={} pending={} status={}",
                        app.audio.current_id,
                        app.audio.cues.len(),
                        app.loads.restore_pending,
                        app.status
                    );
                    return Ok(false);
                }
                app.media.player.set("pause", "yes");
                app.media.player.command(["seek", "1.9", "absolute+exact"]);
                Self::draw(window, cx);
            }
            34 => {
                if !app.media.snapshot.paused || (app.media.snapshot.position - 1.9).abs() > 0.15 {
                    ensure!(
                        self.started.elapsed() < Duration::from_secs(5),
                        "selection audio did not settle paused before right-click clip: paused={} position={}",
                        app.media.snapshot.paused,
                        app.media.snapshot.position
                    );
                    return Ok(false);
                }
                let doc = Self::document(app);
                let start = doc
                    .text
                    .find("is the train")
                    .context("missing clip selection fixture")?;
                let range = start..start + "is the train".len();
                if Self::points(app, Surface::Audio, range.clone()).is_err() {
                    ensure!(
                        self.started.elapsed() < Duration::from_secs(5),
                        "transcript clip selection was not painted: {:?}",
                        app.subtitle_text.borrow().probe_fragments(Surface::Audio)
                    );
                    Self::draw(window, cx);
                    return Ok(false);
                }
                self.position = app.media.snapshot.position;
                self.drag(app, Surface::Audio, range, window, cx)?;
                self.started = Instant::now();
            }
            35 => {
                let selected = app.subtitle_text.borrow().selection_text();
                if selected.is_empty() && self.started.elapsed() < Duration::from_secs(2) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    selected == "is the train",
                    "native transcript drag lost the clip selection: {selected:?}"
                );
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            36 => {
                let doc = Self::document(app);
                let start = doc
                    .text
                    .find("is the train")
                    .context("missing clip selection fixture")?;
                let offset = start + 3;
                let visible = app.audio.scroll.viewport_bounds();
                let click = app
                    .subtitle_text
                    .borrow()
                    .probe_point(Surface::Audio, offset, visible)
                    .context("selected subtitle word was not painted for right click")?;
                observations.push(json!({
                    "event": "audio transcript right-click on selected words",
                    "selected": app.subtitle_text.borrow().selection_text(),
                    "click": [f32::from(click.x), f32::from(click.y)],
                    "clip_mode": app.audio.clip_mode,
                }));
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::RightDown(click),
                        native_probe_input::MouseEvent::RightUp(click),
                    ],
                )?;
                self.started = Instant::now();
            }
            37 => {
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
                    "right-click on selected audio subtitles did not open the clip menu: {:?}",
                    window.context_stack()
                );
                Self::dispatch_keys(window, cx, vec!["down", "enter"]);
                self.started = Instant::now();
            }
            38 => {
                if !app.audio.clip_mode && self.started.elapsed() < Duration::from_secs(2) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    app.audio.clip_mode,
                    "right-click clip menu did not enter clip mode: status={}",
                    app.status
                );
                let (a, b) = Self::word_times(app, 0, "is", "train")?;
                ensure!(
                    app.media
                        .session
                        .loop_a
                        .is_some_and(|v| (v - a).abs() < 0.001)
                        && app
                            .media
                            .session
                            .loop_b
                            .is_some_and(|v| (v - b).abs() < 0.001),
                    "right-click clip selected wrong A-B range: expected {a}..{b}, got {:?}..{:?}",
                    app.media.session.loop_a,
                    app.media.session.loop_b
                );
                ensure!(
                    app.media.session.mode == PlaybackMode::Ab
                        && app.audio.repeat_mode == PlaybackMode::Ab,
                    "right-click clip did not activate A-B mode: session={:?} repeat={:?}",
                    app.media.session.mode,
                    app.audio.repeat_mode
                );
                ensure!(
                    app.value(InputKey::Front, cx) == "is the train"
                        && app.value(InputKey::Back, cx) == "火车🌱什么时候出发？",
                    "right-click clip filled wrong clip text: front={:?} back={:?}",
                    app.value(InputKey::Front, cx),
                    app.value(InputKey::Back, cx)
                );
                ensure!(
                    !app.has_subtitle_selection() && app.assistant.offer.is_none(),
                    "right-click clip left the subtitle selection or selection bar active"
                );
                ensure!(
                    app.status.contains("已按所选字幕设置 A–B"),
                    "right-click clip did not report the selected range: {:?}",
                    app.status
                );
                observations.push(json!({
                    "event": "audio transcript right-click clip result",
                    "a": app.media.session.loop_a,
                    "b": app.media.session.loop_b,
                    "front": app.value(InputKey::Front, cx),
                    "back": app.value(InputKey::Back, cx),
                    "paused": app.media.snapshot.paused,
                    "clip_mode": app.audio.clip_mode,
                }));
                cases.push(json!({"case":"audio subtitle right-click selection sets clip A-B from the selected words","passed":true}));
            }
            39 => {
                let (a, _) = Self::word_times(app, 0, "is", "train")?;
                if (app.media.snapshot.position - a).abs() > 0.08 {
                    ensure!(
                        self.started.elapsed() < Duration::from_secs(3),
                        "right-click clip did not seek to selected A: position={} expected={a}",
                        app.media.snapshot.position
                    );
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    app.media.snapshot.paused && app.audio.clip_mode,
                    "right-click clip changed pause or left clip mode: paused={} clip={}",
                    app.media.snapshot.paused,
                    app.audio.clip_mode
                );
                cases.push(json!({"case":"audio selection clip seeks to the selected start and preserves pause","passed":true}));
            }
            40 => {
                if !app.audio.show_current {
                    app.handle(Action::AudioCurrent, window, cx);
                }
                Self::draw(window, cx);
            }
            41 => {
                let range = 0.."When is the".len();
                if Self::points(app, Surface::Focus, range.clone()).is_err() {
                    ensure!(
                        self.started.elapsed() < Duration::from_secs(5),
                        "current card clip selection was not painted: {:?}",
                        app.subtitle_text.borrow().probe_fragments(Surface::Focus)
                    );
                    Self::draw(window, cx);
                    return Ok(false);
                }
                self.drag(app, Surface::Focus, range, window, cx)?;
                self.started = Instant::now();
            }
            42 => {
                let selected = app.subtitle_text.borrow().selection_text();
                if selected.is_empty() && self.started.elapsed() < Duration::from_secs(2) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    selected == "When is the" && app.audio.clip_mode,
                    "current card selection failed while clip mode stayed active: selected={selected:?} clip={}",
                    app.audio.clip_mode
                );
                Self::draw(window, cx);
                self.started = Instant::now();
            }
            43 => {
                let doc = Self::document(app);
                let offset = doc
                    .text
                    .find("the train")
                    .context("missing current card clip word")?;
                let visible = app.audio.current_scroll.bounds();
                let click = app
                    .subtitle_text
                    .borrow()
                    .probe_point(Surface::Focus, offset, visible)
                    .context("selected current card word was not painted for right click")?;
                observations.push(json!({
                    "event": "audio current card right-click on selected words",
                    "selected": app.subtitle_text.borrow().selection_text(),
                    "click": [f32::from(click.x), f32::from(click.y)],
                    "clip_mode": app.audio.clip_mode,
                }));
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::RightDown(click),
                        native_probe_input::MouseEvent::RightUp(click),
                    ],
                )?;
                self.started = Instant::now();
            }
            44 => {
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
                    "right-click on selected current card words did not open the clip menu: {:?}",
                    window.context_stack()
                );
                Self::dispatch_keys(window, cx, vec!["down", "enter"]);
                self.started = Instant::now();
            }
            45 => {
                let (a, b) = Self::word_times(app, 0, "When", "the")?;
                if !app
                    .media
                    .session
                    .loop_a
                    .is_some_and(|v| (v - a).abs() < 0.001)
                    && self.started.elapsed() < Duration::from_secs(2)
                {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    app.audio.clip_mode
                        && app
                            .media
                            .session
                            .loop_a
                            .is_some_and(|v| (v - a).abs() < 0.001)
                        && app
                            .media
                            .session
                            .loop_b
                            .is_some_and(|v| (v - b).abs() < 0.001)
                        && app.media.session.mode == PlaybackMode::Ab
                        && app.audio.repeat_mode == PlaybackMode::Ab,
                    "current card right-click clip updated wrong range or left clip mode: mode={:?} clip={} a={:?} b={:?} expected {a}..{b}",
                    app.media.session.mode,
                    app.audio.clip_mode,
                    app.media.session.loop_a,
                    app.media.session.loop_b
                );
                ensure!(
                    app.value(InputKey::Front, cx) == "When is the"
                        && app.value(InputKey::Back, cx) == "火车🌱什么时候出发？",
                    "current card right-click clip filled wrong text: front={:?} back={:?}",
                    app.value(InputKey::Front, cx),
                    app.value(InputKey::Back, cx)
                );
                ensure!(
                    !app.has_subtitle_selection() && app.assistant.offer.is_none(),
                    "current card right-click clip left the selection active"
                );
                observations.push(json!({
                    "event": "audio current card right-click clip result",
                    "a": app.media.session.loop_a,
                    "b": app.media.session.loop_b,
                    "front": app.value(InputKey::Front, cx),
                    "clip_mode": app.audio.clip_mode,
                }));
                cases.push(json!({"case":"audio current card right-click selection updates an active clip range","passed":true}));
                app.handle(Action::AudioClipMode, window, cx);
                ensure!(
                    !app.audio.clip_mode
                        && app.media.session.loop_a.is_none()
                        && app.media.session.loop_b.is_none(),
                    "bottom clip toggle did not clear the right-click clip range: clip={} a={:?} b={:?}",
                    app.audio.clip_mode,
                    app.media.session.loop_a,
                    app.media.session.loop_b
                );
                cases.push(json!({"case":"audio bottom clip button still exits the right-click clip range","passed":true}));
                return Ok(true);
            }
            _ => unreachable!(),
        }
        self.stage += 1;
        self.started = Instant::now();
        Ok(false)
    }
}
