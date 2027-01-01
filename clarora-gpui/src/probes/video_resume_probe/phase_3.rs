//! Video resume probe stages 71..=106.
use super::*;

impl Probe {
    pub(super) fn step_phase_3(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
        path: PathBuf,
    ) -> Result<bool> {
        match self.stage {
            71 => {
                // Stopping sentence repeat asynchronously restores the paused position.
                // Capture the keyboard baseline only after that seek settles.
                if !self.stable()
                    || !Self::at(app, &path, POSITION)
                    || app.chat.is_loading()
                    || app.chat.context != clarora_gpui::assistant::CONTEXT
                {
                    return Ok(false);
                }
                app.set(crate::InputKey::Question, "KeyboardProbe", window, cx);
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.focus(window, cx));
                self.keyboard_position = app.media.player.snapshot().position;
                Self::dispatch_plain_keys(window, cx, &["right", "left", "space"]);
                self.advance();
            }
            72 => {
                if !self.stable() {
                    return Ok(false);
                }
                let state = app.media.player.snapshot();
                let input_focused = app
                    .inputs
                    .textarea(crate::InputKey::Question)
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window);
                ensure!(
                    Self::at(app, &path, self.keyboard_position),
                    "输入框按键改变了视频播放：expected={} pos={} paused={} input_focused={} video_focused={} question={:?}",
                    self.keyboard_position,
                    state.position,
                    state.paused,
                    input_focused,
                    window.focused(cx) == Some(app.focus.clone()),
                    app.value(crate::InputKey::Question, cx)
                );
                ensure!(
                    app.value(crate::InputKey::Question, cx).contains(' '),
                    "空格没有进入真实输入框"
                );
                self.record(app, "真实键盘路由/问题输入框左右与空格不控制视频")?;
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| {
                        state.replace_and_mark_text_in_range(None, "中文", None, window, cx);
                        ensure!(
                            state.marked_text_range(window, cx).is_some(),
                            "未建立IME组合文字"
                        );
                        Ok::<_, anyhow::Error>(())
                    })?;
                Self::dispatch_plain_keys(window, cx, &["right", "left", "space"]);
                self.advance();
            }
            73 => {
                if !self.stable() {
                    return Ok(false);
                }
                ensure!(
                    Self::at(app, &path, self.keyboard_position),
                    "IME输入按键穿透到视频"
                );
                self.record(app, "真实InputState组合文字期间方向键与空格不控制视频")?;
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.unmark_text(window, cx));
                app.handle(Action::Assistant, window, cx);
                Self::dispatch_keys(window, cx, &["right"]);
                self.advance();
            }
            74 => {
                if !Self::at(app, &path, 8.) {
                    return Ok(false);
                }
                ensure!(!app.assistant_open, "助手未关闭");
                self.record(app, "收起聚焦问题框的助手后无需点视频/真实右键切句")?;
                Self::dispatch_keys(window, cx, &["left"]);
                self.advance();
            }
            75 => {
                if !Self::at(app, &path, 4.) {
                    return Ok(false);
                }
                self.record(app, "助手关闭后真实左键仍能切回上一句")?;
                Self::dispatch_keys(window, cx, &["space"]);
                self.advance();
            }
            76 => {
                if app.media.player.snapshot().paused {
                    return Ok(false);
                }
                Self::dispatch_keys(window, cx, &["space"]);
                self.advance();
            }
            77 => {
                if !app.media.player.snapshot().paused {
                    return Ok(false);
                }
                self.record(app, "助手关闭后真实空格可播放并再次暂停")?;
                app.open_assistant(window, cx);
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.focus(window, cx));
                app.handle(Action::SeekTo(POSITION), window, cx);
                self.advance();
            }
            78 => {
                if !Self::at(app, &path, POSITION) {
                    return Ok(false);
                }
                Self::dispatch_keys(window, cx, &["right"]);
                self.advance();
            }
            79 => {
                if !Self::at(app, &path, 8.) {
                    return Ok(false);
                }
                self.record(app, "问题框聚焦后点击视频定位动作/真实键盘恢复切句")?;
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.focus(window, cx));
                app.handle(Action::VideoSentenceRepeat(Some(1), Some(3)), window, cx);
                self.advance();
            }
            80 => {
                let state = app.media.player.snapshot();
                if state.paused
                    || !app
                        .media
                        .session
                        .video_sentence()
                        .is_some_and(|s| s.total.is_some() && s.index == 1)
                {
                    return Ok(false);
                }
                Self::dispatch_keys(window, cx, &["right"]);
                self.advance();
            }
            81 => {
                if !app
                    .media
                    .session
                    .video_sentence()
                    .is_some_and(|s| s.total.is_some() && s.index == 2)
                {
                    return Ok(false);
                }
                self.record(app, "问题框聚焦后点击逐句三次动作/真实右键切句保留模式")?;
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.focus(window, cx));
                app.handle(Action::VideoPlayCue(1), window, cx);
                self.advance();
            }
            82 => {
                if app.media.player.snapshot().paused {
                    return Ok(false);
                }
                Self::dispatch_keys(window, cx, &["space"]);
                self.advance();
            }
            83 => {
                if !app.media.player.snapshot().paused {
                    return Ok(false);
                }
                self.record(app, "问题框聚焦后点击字幕播放动作/真实空格可暂停")?;
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.focus(window, cx));
                app.handle(Action::Play, window, cx);
                self.advance();
            }
            84 => {
                if app.media.player.snapshot().paused {
                    return Ok(false);
                }
                Self::dispatch_keys(window, cx, &["space"]);
                self.advance();
            }
            85 => {
                let state = app.media.player.snapshot();
                if !state.paused {
                    return Ok(false);
                }
                self.record(app, "问题框聚焦后点击播放动作/真实空格继续控制视频")?;
                self.keyboard_position = state.position;
                window.open_dialog(cx, |dialog, _, _| dialog.title("键盘焦点回归"));
                Self::dispatch_plain_keys(window, cx, &["right", "space"]);
                self.advance();
            }
            86 => {
                if !self.stable() {
                    return Ok(false);
                }
                let state = app.media.player.snapshot();
                ensure!(window.has_active_dialog(cx), "原生对话框夹具未打开");
                ensure!(
                    state.paused && (state.position - self.keyboard_position).abs() < 0.08,
                    "对话框键盘穿透控制视频"
                );
                self.record(app, "真实窗口对话框期间方向键与空格不穿透播放")?;
                window.close_dialog(cx);
                Self::dispatch_keys(window, cx, &["left"]);
                self.advance();
            }
            87 => {
                if !Self::at(app, &path, 0.) {
                    return Ok(false);
                }
                // The previous stage closes a native dialog, whose 250 ms exit
                // transition keeps a deferred Base Dialog host mounted. Its
                // track-focus mouse handler steals focus and prevents the
                // default while leaving, so wait for the transition to finish
                // before testing real pointer selection in the assistant.
                if self.entered.elapsed() < Duration::from_millis(350) {
                    Self::draw(app, window, cx);
                    return Ok(false);
                }
                match self.fullscreen_edit_stage {
                    0 => {
                        ensure!(app.assistant_open, "fullscreen assistant was not open");
                        app.video.fullscreen = true;
                        app.assistant.offer = None;
                        app.set(crate::InputKey::Question, "before REMOVE after", window, cx);
                        window.focus(&app.focus, cx);
                        Self::draw(app, window, cx);
                        self.fullscreen_edit_stage = 1;
                        return Ok(false);
                    }
                    1 => {
                        let (start, end) = assistant_selection_probe::Probe::positions(
                            app, window, cx, 7, 13, false,
                        )?;
                        native_probe_input::send(
                            window,
                            cx,
                            vec![
                                native_probe_input::MouseEvent::Down(start),
                                native_probe_input::MouseEvent::Drag(end),
                                native_probe_input::MouseEvent::Up(end),
                            ],
                        )?;
                        self.fullscreen_edit_started = Instant::now();
                        self.fullscreen_edit_stage = 2;
                        return Ok(false);
                    }
                    2 => {
                        if self.fullscreen_edit_started.elapsed() < Duration::from_millis(400) {
                            return Ok(false);
                        }
                        let selection = app
                            .inputs
                            .textarea(crate::InputKey::Question)
                            .update(cx, |state, cx| state.selected_text_range(false, window, cx));
                        ensure!(
                            selection.as_ref().is_some_and(|s| s.range == (7..13))
                                && app
                                    .inputs
                                    .textarea(crate::InputKey::Question)
                                    .read(cx)
                                    .focus_handle(cx)
                                    .is_focused(window),
                            "fullscreen assistant lost question selection or focus: {selection:?}"
                        );
                        Self::dispatch_keys(window, cx, &["backspace"]);
                        self.fullscreen_edit_started = Instant::now();
                        self.fullscreen_edit_stage = 3;
                        return Ok(false);
                    }
                    3 => {
                        if self.fullscreen_edit_started.elapsed() < Duration::from_millis(200) {
                            return Ok(false);
                        }
                        ensure!(
                            app.value(crate::InputKey::Question, cx) == "before  after"
                                && app.video.fullscreen
                                && Self::at(app, &path, 0.),
                            "fullscreen assistant deletion changed video or failed to edit the question"
                        );
                        self.record(app, "全屏助手鼠标选区退格删除且视频保持暂停")?;
                        self.fullscreen_edit_stage = 4;
                    }
                    4 => {}
                    _ => unreachable!(),
                }
                self.record(app, "关闭对话框后真实键盘恢复视频导航")?;
                app.video.fullscreen = true;
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.focus(window, cx));
                app.handle(Action::Assistant, window, cx);
                Self::dispatch_keys(window, cx, &["right"]);
                self.advance();
            }
            88 => {
                if !Self::at(app, &path, 4.) {
                    return Ok(false);
                }
                ensure!(!app.assistant_open, "全屏助手没有收起");
                self.record(app, "全屏渲染分支收起助手后真实方向键恢复")?;
                app.video.fullscreen = false;
                if let Some((enabled, open, legacy, question)) =
                    self.assistant_before_keyboard.take()
                {
                    app.assistant.enabled = enabled;
                    app.assistant_open = open;
                    app.assistant.legacy = legacy;
                    app.set(crate::InputKey::Question, question, window, cx);
                    app.chat_requested_context.clear();
                }
                app.handle(Action::Rate(1.), window, cx);
                app.handle(Action::VideoSentenceRepeat(Some(0), Some(3)), window, cx);
                app.media.player.set("pause", "yes");
                self.advance();
            }
            89 => {
                let state = app.media.player.snapshot();
                let Some(session) = app.media.session.video_sentence() else {
                    return Ok(false);
                };
                if !Self::at(app, &path, 0.)
                    || !state.sentence_repeat.as_ref().is_some_and(|repeat| {
                        repeat.request_id == session.request_id && repeat.total_plays == Some(3)
                    })
                {
                    return Ok(false);
                }
                self.timeline_request = session.request_id;
                app.handle(Action::VideoPlayCue(1), window, cx);
                ensure!(
                    app.video.sentence_repeat.is_some()
                        && app.media.session.video_sentence().is_some_and(|s| {
                            s.total.is_some()
                                && s.index == 1
                                && s.request_id != self.timeline_request
                        }),
                    "点击字幕正文清除了三次模式或未切换到目标句"
                );
                self.advance();
            }
            90 => {
                if !Self::clicked_cue_playing(app, &path, 1, true) {
                    return Ok(false);
                }
                self.record(app, "暂停三次模式点击字幕/目标句首从第一遍播放且保留模式")?;
                app.handle(Action::VideoPlayCue(2), window, cx);
                app.handle(Action::VideoPlayCue(0), window, cx);
                app.handle(Action::VideoPlayCue(1), window, cx);
                app.media.player.set("pause", "yes");
                self.advance();
            }
            91 => {
                let state = app.media.player.snapshot();
                let Some(session) = app.media.session.video_sentence() else {
                    return Ok(false);
                };
                if !Self::at(app, &path, 4.)
                    || !state.sentence_repeat.as_ref().is_some_and(|repeat| {
                        repeat.request_id == session.request_id
                            && repeat.total_plays == Some(3)
                            && repeat.current_play == 1
                    })
                {
                    return Ok(false);
                }
                ensure!(
                    app.video.sentence_repeat.is_some()
                        && session.total.is_some()
                        && session.index == 1,
                    "连续点击字幕后没有保留最终目标句的三次模式"
                );
                self.record(app, "三次模式快速连续点击/最终句生效且旧完成事件不拉回")?;
                app.handle(Action::VideoPlayCue(usize::MAX), window, cx);
                ensure!(
                    app.video.sentence_repeat.is_some()
                        && app.media.session.video_sentence().is_some_and(|s| {
                            s.index == 1 && s.request_id == session.request_id
                        }),
                    "无效字幕行清除了有效三次模式或替换了原请求"
                );
                self.record(app, "无效字幕点击保留当前模式和请求")?;
                self.timeline_request = session.request_id;
                app.handle(Action::VideoPlayCue(1), window, cx);
                self.advance();
            }
            92 => {
                if !Self::clicked_cue_playing(app, &path, 1, true) {
                    return Ok(false);
                }
                ensure!(
                    app.media.session.video_sentence().unwrap().request_id != self.timeline_request,
                    "点击同一句没有从第一遍重新建立重复"
                );
                self.record(app, "点击当前字幕句从句首和第一遍重新开始三次")?;
                app.handle(Action::Rate(8.), window, cx);
                self.advance();
            }
            93 => {
                let state = app.media.player.snapshot();
                let Some(session) = app
                    .media
                    .session
                    .video_sentence()
                    .filter(|s| s.total.is_some() && s.index == 2)
                else {
                    return Ok(false);
                };
                if !state.sentence_repeat.as_ref().is_some_and(|repeat| {
                    repeat.request_id == session.request_id && repeat.total_plays == Some(3)
                }) {
                    return Ok(false);
                }
                ensure!(
                    app.video.sentence_repeat.is_some(),
                    "点击字幕后的自然下一句丢失三次模式"
                );
                self.record(app, "点击字幕后真实完成三遍/自动下一句继续三遍")?;
                app.handle(Action::Rate(1.), window, cx);
                app.handle(Action::VideoSentenceRepeat(Some(0), None), window, cx);
                app.media.player.set("pause", "yes");
                self.advance();
            }
            94 => {
                let state = app.media.player.snapshot();
                let Some(session) = app
                    .media
                    .session
                    .video_sentence()
                    .filter(|s| s.total.is_none() && s.index == 0)
                else {
                    return Ok(false);
                };
                if !Self::at(app, &path, 0.)
                    || !state.sentence_repeat.as_ref().is_some_and(|repeat| {
                        repeat.request_id == session.request_id && repeat.total_plays.is_none()
                    })
                {
                    return Ok(false);
                }
                app.handle(Action::VideoPlayCue(1), window, cx);
                ensure!(
                    app.video.sentence_repeat.is_none()
                        && app
                            .media
                            .session
                            .video_sentence()
                            .is_some_and(|s| s.total.is_none() && s.index == 1),
                    "点击字幕正文清除了无限重复模式"
                );
                self.advance();
            }
            95 => {
                if !Self::clicked_cue_playing(app, &path, 1, false) {
                    return Ok(false);
                }
                self.record(app, "无限重复时点击字幕/继续无限重复目标句")?;
                app.handle(Action::Rate(8.), window, cx);
                app.handle(Action::VideoSentenceRepeat(Some(2), Some(3)), window, cx);
                self.advance();
            }
            96 => {
                let state = app.media.player.snapshot();
                let Some(session) = app
                    .media
                    .session
                    .video_sentence()
                    .filter(|s| s.total.is_some() && s.index == 2)
                else {
                    return Ok(false);
                };
                if !state.paused
                    || !state.sentence_repeat.as_ref().is_some_and(|repeat| {
                        repeat.request_id == session.request_id && repeat.finished
                    })
                {
                    return Ok(false);
                }
                app.handle(Action::Rate(1.), window, cx);
                app.handle(Action::VideoPlayCue(0), window, cx);
                ensure!(
                    app.video.sentence_repeat.is_some(),
                    "末句完成后点击字幕退出了三次模式"
                );
                self.advance();
            }
            97 => {
                if !Self::clicked_cue_playing(app, &path, 0, true) {
                    return Ok(false);
                }
                self.record(app, "末句完成三次后点击首句/保留模式并重新播放三遍")?;
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                app.handle(Action::VideoPlayCue(2), window, cx);
                self.advance();
            }
            98 => {
                if !self.blind_repeat_started {
                    let state = app.media.player.snapshot();
                    if state.paused || state.position < 7.95 || state.position > 9. {
                        return Ok(false);
                    }
                    ensure!(
                        app.video.sentence_repeat.is_none()
                            && app.media.session.video_sentence().is_none()
                            && state.sentence_repeat.is_none(),
                        "普通模式点击字幕错误启用了句子重复"
                    );
                    self.record(app, "普通模式点击字幕仍从目标句正常播放")?;
                    app.handle(Action::VideoSentenceRepeat(Some(1), Some(4)), window, cx);
                    ensure!(
                        app.video.sentence_repeat == Some(4)
                            && app.media.session.video_sentence().is_some_and(|session| {
                                session.total == Some(4) && session.index == 1
                            })
                            && clarora_gpui::video_repeat::blind_plays(4) == 2,
                        "4 遍盲听没有建立单句请求或前半隐藏范围"
                    );
                    ensure!(app.video_repeat_blind(), "四遍盲听首遍没有隐藏字幕");
                    self.record(app, "每句四遍前两遍无字幕的请求已建立")?;
                    self.blind_repeat_started = true;
                    return Ok(false);
                }
                let state = app.media.player.snapshot();
                let repeat = state
                    .sentence_repeat
                    .as_ref()
                    .context("四遍盲听请求在字幕半程前结束")?;
                let ui_play = app
                    .media
                    .snapshot
                    .sentence_repeat
                    .as_ref()
                    .map(|repeat| repeat.current_play);
                if repeat.current_play < 3 || ui_play.is_none_or(|play| play < 3) {
                    ensure!(
                        self.entered.elapsed() < Duration::from_secs(15),
                        "四遍盲听没有进入后两遍字幕阶段：player={repeat:?}, ui={ui_play:?}",
                    );
                    return Ok(false);
                }
                ensure!(
                    !app.video_repeat_blind(),
                    "四遍盲听第三遍仍被标记为无字幕：player={repeat:?}, ui={ui_play:?}"
                );
                let expected = app
                    .video
                    .cues
                    .get(1)
                    .context("缺少四遍盲听字幕夹具")?
                    .text
                    .clone();
                let caption = app.video_active_caption(app.video_is_active());
                ensure!(
                    caption == expected,
                    "四遍盲听后两遍没有显示当前句字幕：caption={caption:?}, expected={expected:?}, repeat={repeat:?}, position={}",
                    state.position
                );
                self.record(app, "四遍盲听后两遍恢复显示当前句字幕")?;
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                ensure!(
                    app.video.sentence_repeat.is_none()
                        && app.media.session.video_sentence().is_none(),
                    "退出四遍盲听后仍保留单句请求"
                );
                self.record(app, "四遍盲听可退出并清除单句请求")?;
                app.lib.set_setting("video_progress_v1", "")?;
                app.lib.set_setting("last_video_position", "")?;
                app.video_progress = video_progress::Progress::load(&app.lib);
                let series = bilibili::Series {
                    title: "Progress fixture".into(),
                    base: "https://www.bilibili.com/video/BV1xx411c7mD".into(),
                    requested: 0,
                    current: Some(0),
                    parts: vec![
                        bilibili::Part {
                            number: 1,
                            title: "A".into(),
                            duration: 12.,
                            path: Some(path.clone()),
                        },
                        bilibili::Part {
                            number: 2,
                            title: "B".into(),
                            duration: 12.,
                            path: Some(other_video(&app.lib)),
                        },
                    ],
                };
                for (index, part) in series.parts.iter().enumerate() {
                    if let Some(part_path) = &part.path {
                        clarora_gpui::video_source::Origin::from_bilibili_series(&series, index)?
                            .write_sidecar(part_path)?;
                    }
                }
                app.video.series = Some(series);
                app.handle(Action::SelectPart(0), window, cx);
                self.advance();
            }
            99 => {
                if !self.stable() || !Self::at_part(app, &path) {
                    return Ok(false);
                }
                app.media.player.set("pause", "yes");
                app.handle(Action::SeekTo(2.), window, cx);
                self.advance();
            }
            100 => {
                if !Self::at(app, &path, 2.) {
                    return Ok(false);
                }
                app.save_video_progress();
                app.handle(Action::SelectPart(1), window, cx);
                self.advance();
            }
            101 => {
                let state = app.media.player.snapshot();
                if !self.stable()
                    || state.path != other_video(&app.lib).to_string_lossy()
                    || state.duration < 11.9
                    || app.video.pending_start.is_some()
                {
                    return Ok(false);
                }
                app.media.player.set("pause", "yes");
                app.handle(Action::SeekTo(3.), window, cx);
                self.advance();
            }
            102 => {
                if !Self::at(app, &other_video(&app.lib), 3.) {
                    return Ok(false);
                }
                app.save_video_progress();
                let key_a = video_progress::item_key(&app.video.collection, &path);
                let key_b = video_progress::item_key(&app.video.collection, &other_video(&app.lib));
                let saved = video_progress::Progress::load(&app.lib);
                ensure!(
                    key_a != key_b
                        && saved
                            .get(&key_a)
                            .is_some_and(|item| (item.position - 2.).abs() < 0.18)
                        && saved
                            .get(&key_b)
                            .is_some_and(|item| (item.position - 3.).abs() < 0.18),
                    "多个分P进度未按身份分别保存"
                );
                self.record(app, "分P A/B 各自保存 2.0/3.0 秒进度")?;
                app.handle(Action::Page("settings".into()), window, cx);
                self.advance();
            }
            103 => {
                app.handle(Action::Page("video".into()), window, cx);
                self.advance();
            }
            104 => {
                if !self.stable()
                    || !Self::at(app, &other_video(&app.lib), 3.)
                    || app.video.pending_start.is_some()
                {
                    return Ok(false);
                }
                self.record(app, "切回视频恢复 B 分P的 3.0 秒")?;
                app.handle(Action::SelectPart(0), window, cx);
                self.advance();
            }
            105 => {
                let state = app.media.player.snapshot();
                if !self.stable()
                    || state.path != path.to_string_lossy()
                    || state.duration <= 0.
                    || state.position < 1.9
                    || state.position > 4.0
                    || app.video.pending_start.is_some()
                {
                    return Ok(false);
                }
                ensure!(!state.paused, "手动选择分P没有开始播放");
                self.record(app, "手动选择 A 分P恢复自己的进度并开始播放")?;
                app.media.player.set("pause", "yes");
                app.handle(Action::SeekTo(8.5), window, cx);
                self.advance();
            }
            106 => {
                if !Self::at(app, &path, 8.5) || app.video.cues.len() != 3 {
                    return Ok(false);
                }
                app.video.tab = 1;
                app.video.follow = false;
                app.video.scroll.scroll_to(ListOffset {
                    item_ix: 0,
                    offset_in_item: px(0.),
                });
                app.save_video_progress();
                app.handle(Action::Page("settings".into()), window, cx);
                self.advance();
            }
            _ => unreachable!(),
        }
        Ok(false)
    }
}
