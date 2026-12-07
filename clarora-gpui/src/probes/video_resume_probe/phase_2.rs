//! Video resume probe stages 34..=70.
use super::*;

impl Probe {
    pub(super) fn step_phase_2(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
        path: PathBuf,
    ) -> Result<bool> {
        match self.stage {
            34 => {
                let state = app.media.player.snapshot();
                if state.paused
                    || !state
                        .sentence_repeat
                        .as_ref()
                        .is_some_and(|s| padded_native(s, 4., 8.) && s.total_plays == Some(3))
                {
                    return Ok(false);
                }
                app.video.seek_dragging = true;
                app.video.seek_drag_target = None;
                self.timeline_request = app
                    .media
                    .session
                    .video_sentence()
                    .context("当前句请求缺失")?
                    .request_id;
                app.handle(Action::VideoTimelineSeek(6.6), window, cx);
                let request = app
                    .media
                    .session
                    .video_sentence()
                    .context("音轨点击清掉三次")?
                    .request_id;
                ensure!(
                    app.video.sentence_repeat.is_some()
                        && app
                            .media
                            .session
                            .video_sentence()
                            .is_some_and(|s| s.index == 1 && padded_range(s, 4., 8.)),
                    "句内音轨定位改变了当前句或模式"
                );
                ensure!(request == self.timeline_request, "句内定位重建了三次请求");
                for time in [6.7, 6.9, 7.1] {
                    app.handle(Action::VideoTimelineSeek(time), window, cx);
                }
                ensure!(
                    app.media.session.video_sentence().unwrap().request_id == request,
                    "同句拖动反复重置循环"
                );
                app.video.seek_dragging = false;
                app.video.seek_drag_target = None;
                self.advance();
            }
            35 => {
                let state = app.media.player.snapshot();
                if state.paused
                    || state.position < 7.0
                    || state.position > 7.6
                    || !state.sentence_repeat.as_ref().is_some_and(|s| {
                        s.request_id == self.timeline_request
                            && padded_native(s, 4., 8.)
                            && s.total_plays == Some(3)
                            && s.current_play == 1
                    })
                {
                    return Ok(false);
                }
                self.record(
                    app,
                    "播放中句内精确定位/连续拖动使用最后点/保留同一三次请求",
                )?;
                app.handle(Action::Play, window, cx);
                self.advance();
            }
            36 => {
                if !app.media.player.snapshot().paused {
                    return Ok(false);
                }
                app.handle(Action::VideoTimelineSeek(9.1), window, cx);
                self.advance();
            }
            37 => {
                let state = app.media.player.snapshot();
                if !state.paused
                    || state.position < 7.9
                    || state.position >= 8.
                    || !state.sentence_repeat.as_ref().is_some_and(|s| {
                        s.request_id == self.timeline_request
                            && padded_native(s, 4., 8.)
                            && s.total_plays == Some(3)
                            && s.current_play == 1
                    })
                {
                    return Ok(false);
                }
                ensure!(app.video.sentence_repeat.is_some(), "暂停定位丢模式");
                self.record(app, "暂停时点击后句吸附当前句尾/不切句不换请求")?;
                app.handle(Action::VideoTimelineSeek(0.), window, cx);
                self.advance();
            }
            38 => {
                let state = app.media.player.snapshot();
                if !state.paused
                    || (state.position - 4.).abs() > 0.18
                    || !state.sentence_repeat.as_ref().is_some_and(|s| {
                        s.request_id == self.timeline_request && padded_native(s, 4., 8.)
                    })
                {
                    return Ok(false);
                }
                self.record(app, "三次模式点击当前句之前吸附本句句首")?;
                app.handle(Action::VideoTimelineSeek(12.), window, cx);
                self.advance();
            }
            39 => {
                let state = app.media.player.snapshot();
                if !state.paused
                    || state.position < 7.9
                    || state.position >= 8.
                    || !state.sentence_repeat.as_ref().is_some_and(|s| {
                        s.request_id == self.timeline_request && padded_native(s, 4., 8.)
                    })
                {
                    return Ok(false);
                }
                self.record(app, "三次模式点击全视频终点仍吸附当前句尾")?;
                app.reset_video_sentence_request();
                app.video.set_cues(vec![
                    Cue {
                        track: None,
                        start: 0.,
                        end: 1.,
                        text: "First".into(),
                    },
                    Cue {
                        track: None,
                        start: 3.,
                        end: 4.,
                        text: "After gap".into(),
                    },
                    Cue {
                        track: None,
                        start: 7.,
                        end: 8.,
                        text: "Last valid".into(),
                    },
                    Cue {
                        track: None,
                        start: 13.,
                        end: 14.,
                        text: "Outside duration".into(),
                    },
                ]);
                app.handle(Action::VideoSentenceRepeat(Some(1), Some(3)), window, cx);
                self.timeline_request = app
                    .media
                    .session
                    .video_sentence()
                    .context("稀疏字幕请求缺失")?
                    .request_id;
                app.media.player.set("pause", "yes");
                app.handle(Action::VideoTimelineSeek(2.), window, cx);
                self.advance();
            }
            40 => {
                let state = app.media.player.snapshot();
                if !state.paused
                    || (state.position - 3.).abs() > 0.18
                    || !state.sentence_repeat.as_ref().is_some_and(|s| {
                        s.request_id == self.timeline_request
                            && padded_native(s, 3., 4.)
                            && s.total_plays == Some(3)
                    })
                {
                    return Ok(false);
                }
                self.record(app, "点击句间空白吸附当前句首/不改变当前句")?;
                app.handle(Action::VideoTimelineSeek(12.), window, cx);
                self.advance();
            }
            41 => {
                let state = app.media.player.snapshot();
                if !state.paused
                    || state.position < 3.9
                    || state.position >= 4. + clarora_gpui::video_repeat::END_PADDING
                    || !state.sentence_repeat.as_ref().is_some_and(|s| {
                        s.request_id == self.timeline_request
                            && padded_native(s, 3., 4.)
                            && s.total_plays == Some(3)
                    })
                {
                    return Ok(false);
                }
                self.record(app, "音轨末尾点击不切入后句或越界字幕/吸附当前句尾")?;
                ensure!(
                    app.handle_video_arrow_key(&Self::key("right", false), window, cx),
                    "精确音轨定位后方向键未交给视频"
                );
                ensure!(
                    app.video.sentence_repeat.is_some()
                        && app
                            .media
                            .session
                            .video_sentence()
                            .is_some_and(|s| s.index == 2 && padded_range(s, 7., 8.)),
                    "音轨仅句内定位后方向键不能正常切换字幕句"
                );
                self.record(app, "音轨仅限当前句/方向键仍能切下一句并保留三次")?;
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                // Keyboard sentence stepping starts playback. The following
                // ordinary-seek case uses an explicitly paused fixture.
                app.media.player.set("pause", "yes");
                app.handle(Action::VideoTimelineSeek(5.5), window, cx);
                self.advance();
            }
            42 => {
                if !Self::at(app, &path, 5.5) {
                    return Ok(false);
                }
                ensure!(
                    app.video.sentence_repeat.is_none()
                        && app.media.session.video_sentence().is_none(),
                    "普通音轨定位误启用三次"
                );
                self.record(app, "普通模式音轨仍精确定位到点击时间")?;
                app.handle(Action::VideoSentenceRepeat(Some(0), Some(3)), window, cx);
                app.reset_video_sentence_request();
                app.video.set_cues(vec![]);
                app.media.player.set("pause", "yes");
                app.media.player.command([
                    "seek".into(),
                    POSITION.to_string(),
                    "absolute+exact".into(),
                ]);
                self.advance();
            }
            43 => {
                if !Self::at(app, &path, POSITION) {
                    return Ok(false);
                }
                app.handle(Action::VideoTimelineSeek(10.), window, cx);
                ensure!(
                    app.video.sentence_repeat.is_some()
                        && app.video.pending_start.as_ref().is_some_and(|p| p
                            .selected_time
                            .is_some_and(|t| (t - POSITION).abs() < 0.18)),
                    "未就绪音轨定位把点击点当成当前句锚点"
                );
                self.record(app, "字幕未就绪时保留原位置作为当前句锚点/单独等待点击目标")?;
                app.video.set_cues(vec![
                    Cue {
                        track: None,
                        start: 1.,
                        end: 2.,
                        text: "First".into(),
                    },
                    Cue {
                        track: None,
                        start: 6.,
                        end: 7.,
                        text: "Selected later".into(),
                    },
                    Cue {
                        track: None,
                        start: 9.,
                        end: 10.,
                        text: "Last".into(),
                    },
                ]);
                self.advance();
            }
            44 => {
                let state = app.media.player.snapshot();
                if !state.paused
                    || state.position < 6.9
                    || state.position >= 7. + clarora_gpui::video_repeat::END_PADDING
                    || !state.sentence_repeat.as_ref().is_some_and(|s| {
                        padded_native(s, 6., 7.)
                            && s.total_plays == Some(3)
                            && s.current_play == 1
                            && app.media.session.video_sentence().is_some_and(|session| {
                                session.index == 1 && session.request_id == s.request_id
                            })
                    })
                {
                    return Ok(false);
                }
                self.record(app, "迟到字幕仍选原句/将句外点击吸附本句尾并保留暂停")?;
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                app.video.set_cues(vec![
                    Cue {
                        track: None,
                        start: 1.,
                        end: 2.,
                        text: "First after silence".into(),
                    },
                    Cue {
                        track: None,
                        start: 4.,
                        end: 5.,
                        text: "After a gap".into(),
                    },
                    Cue {
                        track: None,
                        start: 8.,
                        end: 9.,
                        text: "Last valid".into(),
                    },
                    Cue {
                        track: None,
                        start: 13.,
                        end: 14.,
                        text: "Outside video".into(),
                    },
                ]);
                app.handle(Action::SeekTo(0.), window, cx);
                self.advance();
            }
            45 => {
                if !Self::at(app, &path, 0.) || app.video_repeat_cue().is_some() {
                    return Ok(false);
                }
                app.handle(Action::VideoSentenceRepeat(None, Some(3)), window, cx);
                ensure!(
                    app.video.sentence_repeat.is_some()
                        && app
                            .media
                            .session
                            .video_sentence()
                            .is_some_and(|s| s.index == 0),
                    "未选句时无法从首条字幕开启三次模式"
                );
                self.advance();
            }
            46 => {
                let state = app.media.player.snapshot();
                if state.paused
                    || !state
                        .sentence_repeat
                        .as_ref()
                        .is_some_and(|s| padded_native(s, 1., 2.) && s.total_plays == Some(3))
                {
                    return Ok(false);
                }
                self.record(app, "首句前无需选中字幕即可开启三次播放")?;
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                app.media.player.set("pause", "yes");
                app.handle(Action::SeekTo(4.4), window, cx);
                self.advance();
            }
            47 => {
                if !Self::at(app, &path, 4.4) {
                    return Ok(false);
                }
                app.video.active = None;
                app.handle(Action::VideoSentenceRepeat(None, Some(3)), window, cx);
                ensure!(
                    app.media
                        .session
                        .video_sentence()
                        .is_some_and(|s| s.index == 1),
                    "未按真实时钟选择当前句"
                );
                self.advance();
            }
            48 => {
                let state = app.media.player.snapshot();
                if state.paused
                    || !state
                        .sentence_repeat
                        .as_ref()
                        .is_some_and(|s| padded_native(s, 4., 5.) && s.total_plays == Some(3))
                {
                    return Ok(false);
                }
                self.record(app, "未点选字幕时从当前播放句开启三次")?;
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                app.media.player.set("pause", "yes");
                app.handle(Action::SeekTo(2.5), window, cx);
                self.advance();
            }
            49 => {
                if !Self::at(app, &path, 2.5) || app.video_repeat_cue().is_some() {
                    return Ok(false);
                }
                app.handle(Action::VideoSentenceRepeat(None, Some(3)), window, cx);
                self.advance();
            }
            50 => {
                let state = app.media.player.snapshot();
                if state.paused
                    || !state
                        .sentence_repeat
                        .as_ref()
                        .is_some_and(|s| padded_native(s, 4., 5.) && s.total_plays == Some(3))
                {
                    return Ok(false);
                }
                self.record(app, "句间空白无需选句即可从下一有效句开启三次")?;
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                app.media.player.set("pause", "yes");
                app.handle(Action::SeekTo(11.5), window, cx);
                self.advance();
            }
            51 => {
                if !Self::at(app, &path, 11.5) {
                    return Ok(false);
                }
                app.handle(Action::VideoSentenceRepeat(None, Some(3)), window, cx);
                self.advance();
            }
            52 => {
                let state = app.media.player.snapshot();
                if state.paused
                    || !state
                        .sentence_repeat
                        .as_ref()
                        .is_some_and(|s| padded_native(s, 8., 9.) && s.total_plays == Some(3))
                {
                    return Ok(false);
                }
                self.record(app, "字幕末尾直接开启三次取最后有效句并跳过越界字幕")?;
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                app.video.set_cues(vec![]);
                app.media.player.set("pause", "yes");
                app.handle(Action::SeekTo(6.4), window, cx);
                self.advance();
            }
            53 => {
                if !Self::at(app, &path, 6.4) {
                    return Ok(false);
                }
                app.handle(Action::VideoSentenceRepeat(None, Some(3)), window, cx);
                ensure!(
                    app.video.sentence_repeat.is_some()
                        && app.media.session.video_sentence().is_none()
                        && app.video.pending_start.as_ref().is_some_and(|p| {
                            p.path == path
                                && p.selected_time.is_some_and(|t| (t - 6.4).abs() < 0.18)
                                && !p.paused
                        }),
                    "无字幕开启没有保留模式和当前播放位置"
                );
                self.record(app, "无字幕可先开启三次模式并等待字幕/不启动ASR")?;
                ensure!(!app.tasks.foreground.is_running(), "选择模式误触发后台任务");
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                app.video.set_cues(vec![Cue {
                    track: None,
                    start: 6.,
                    end: 7.,
                    text: "Late after stop".into(),
                }]);
                self.advance();
            }
            54 => {
                if !self.stable() || !app.media.player.snapshot().paused {
                    return Ok(false);
                }
                ensure!(
                    app.video.sentence_repeat.is_none()
                        && app.video.pending_start.is_none()
                        && app.media.session.video_sentence().is_none(),
                    "停止后迟到字幕重新启用了三次"
                );
                self.record(app, "等待字幕期间可停止且迟到字幕不重启")?;
                app.video.set_cues(vec![]);
                app.handle(Action::VideoSentenceRepeat(None, Some(3)), window, cx);
                app.video.set_cues(vec![
                    Cue {
                        track: None,
                        start: 1.,
                        end: 2.,
                        text: "First".into(),
                    },
                    Cue {
                        track: None,
                        start: 6.,
                        end: 7.,
                        text: "Current when enabled".into(),
                    },
                    Cue {
                        track: None,
                        start: 9.,
                        end: 10.,
                        text: "Last".into(),
                    },
                ]);
                self.advance();
            }
            55 => {
                let state = app.media.player.snapshot();
                if state.paused
                    || !state
                        .sentence_repeat
                        .as_ref()
                        .is_some_and(|s| padded_native(s, 6., 7.) && s.total_plays == Some(3))
                {
                    return Ok(false);
                }
                self.record(app, "迟到字幕按开启时的位置自动开始三次")?;
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                ensure!(app.open(other_video(&app.lib)), "未就绪视频夹具打开失败");
                app.handle(Action::VideoSentenceRepeat(None, Some(3)), window, cx);
                ensure!(
                    app.video.sentence_repeat.is_some()
                        && app
                            .video
                            .pending_start
                            .as_ref()
                            .is_some_and(|p| p.path == other_video(&app.lib)),
                    "媒体未就绪时不能直接开启三次"
                );
                self.advance();
            }
            56 => {
                let state = app.media.player.snapshot();
                if state.path != other_video(&app.lib).to_string_lossy()
                    || !app
                        .media
                        .session
                        .video_sentence()
                        .is_some_and(|s| s.total.is_some() && s.range.1 < 2.)
                    || state
                        .sentence_repeat
                        .as_ref()
                        .is_none_or(|s| s.total_plays != Some(3))
                {
                    return Ok(false);
                }
                self.record(app, "视频未就绪时直接开启/字幕载入后只循环新视频句子")?;
                app.handle(Action::Page("settings".into()), window, cx);
                ensure!(
                    app.video.sentence_repeat.is_some()
                        && app.media.session.video_sentence().is_none()
                        && app.video.pending_start.is_none(),
                    "离开视频没有保留三次偏好或留下运行请求"
                );
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                app.handle(Action::Page("video".into()), window, cx);
                ensure!(app.open(path.clone()), "页面保留夹具打开失败");
                app.media.player.set("pause", "yes");
                self.advance();
            }
            57 => {
                if !Self::at(app, &path, 0.) || app.video.cues.len() != 3 {
                    return Ok(false);
                }
                app.handle(Action::SeekTo(POSITION), window, cx);
                self.advance();
            }
            58 => {
                if !Self::at(app, &path, POSITION) {
                    return Ok(false);
                }
                app.handle(Action::VideoSentenceRepeat(Some(1), Some(3)), window, cx);
                app.media.player.set("pause", "yes");
                self.advance();
            }
            59 => {
                if !Self::paused_middle_repeat(app, &path) {
                    return Ok(false);
                }
                app.handle(Action::Page("settings".into()), window, cx);
                ensure!(
                    app.video.sentence_repeat.is_some()
                        && app.media.session.video_sentence().is_none()
                        && app.video.pending_start.is_none(),
                    "三次模式离开到设置后被关闭或继续控制播放器"
                );
                app.handle(Action::Page("video".into()), window, cx);
                self.advance();
            }
            60 => {
                if !Self::paused_middle_repeat(app, &path) {
                    return Ok(false);
                }
                self.record(app, "三次模式设置往返保留原字幕句/暂停/第一遍")?;
                app.handle(Action::Page("meditation".into()), window, cx);
                ensure!(app.video.sentence_repeat.is_some(), "进入冥想清掉三次偏好");
                app.handle(Action::Page("video".into()), window, cx);
                self.advance();
            }
            61 => {
                if !Self::paused_middle_repeat(app, &path) {
                    return Ok(false);
                }
                self.record(app, "三次模式冥想快速往返仍恢复原句并暂停")?;
                app.card_filter = "clip".into();
                app.handle(Action::Page("flashcard".into()), window, cx);
                self.advance();
            }
            62 => {
                let state = app.media.player.snapshot();
                if !app.cards_ready()
                    || app
                        .current_card()
                        .is_none_or(|c| c.id != "resume-same-video-clip")
                    || state.path != path.to_string_lossy()
                    || state.position < 0.95
                    || state.position > 2.2
                    || state.sentence_repeat.is_some()
                {
                    return Ok(false);
                }
                ensure!(
                    app.video.sentence_repeat.is_some()
                        && app.media.session.video_sentence().is_none()
                        && app.video.pending_start.is_none(),
                    "闪卡播放丢失视频偏好或被视频循环接管"
                );
                self.record(app, "三次偏好保留/同源片段闪卡按自身范围播放无旧循环")?;
                app.handle(Action::Page("video".into()), window, cx);
                self.advance();
            }
            63 => {
                if !Self::paused_middle_repeat(app, &path) {
                    return Ok(false);
                }
                self.record(app, "同源片段闪卡返回视频恢复原句三次而非片段起点")?;
                app.handle(Action::Page("listening".into()), window, cx);
                self.advance();
            }
            64 => {
                let state = app.media.player.snapshot();
                if app.audio.current_id.is_empty()
                    || state.duration < 7.9
                    || state.duration > 8.1
                    || !state.paused
                    || state.sentence_repeat.is_some()
                    || app
                        .media
                        .session
                        .path
                        .as_ref()
                        .is_none_or(|p| p.to_string_lossy() != state.path)
                {
                    return Ok(false);
                }
                app.handle(Action::SeekTo(4.25), window, cx);
                app.handle(Action::Repeat, window, cx);
                ensure!(
                    app.video.sentence_repeat.is_some()
                        && app.media.session.video_sentence().is_none()
                        && app.video.pending_start.is_none(),
                    "音频SeekTo/Repeat改变了视频三次偏好或启动视频循环"
                );
                self.advance();
            }
            65 => {
                let state = app.media.player.snapshot();
                if (state.position - 4.25).abs() > 0.18 || !state.paused {
                    return Ok(false);
                }
                ensure!(state.sentence_repeat.is_none(), "视频循环施加到了音频");
                self.record(app, "音频定位与重复操作保持独立/不清视频三次偏好")?;
                app.handle(Action::Page("video".into()), window, cx);
                self.advance();
            }
            66 => {
                if !Self::paused_middle_repeat(app, &path) {
                    return Ok(false);
                }
                self.record(app, "音频返回视频仍恢复原句三次/保持暂停")?;
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                app.handle(Action::Page("meditation".into()), window, cx);
                app.handle(Action::Page("video".into()), window, cx);
                self.advance();
            }
            67 => {
                let state = app.media.player.snapshot();
                if !Self::at(app, &path, 4.) || !self.stable() {
                    return Ok(false);
                }
                ensure!(
                    app.video.sentence_repeat.is_none()
                        && app.media.session.video_sentence().is_none()
                        && app.video.pending_start.is_none()
                        && state.sentence_repeat.is_none(),
                    "明确停止后页面往返恢复了旧三次模式: repeat={:?} session={:?} pending={} state_repeat={:?} item={:?}",
                    app.video.sentence_repeat,
                    app.media.session.video_sentence(),
                    app.video.pending_start.is_some(),
                    state.sentence_repeat,
                    video_progress::Progress::load(&app.lib)
                        .get(&video_progress::item_key(&app.video.collection, &path))
                        .cloned()
                );
                self.record(app, "明确停止三次后切页返回继续普通模式")?;
                app.handle(Action::SeekTo(POSITION), window, cx);
                let subtitle = video_subtitles::save(
                    &app.lib,
                    &path,
                    &[
                        Cue {
                            track: None,
                            start: 0.,
                            end: 4.,
                            text: "Before resume.".into(),
                        },
                        Cue {
                            track: None,
                            start: 4.,
                            end: 8.,
                            text: "Resume this sentence.".into(),
                        },
                        Cue {
                            track: None,
                            start: 8.,
                            end: 12.,
                            text: "After resume.".into(),
                        },
                    ],
                    &process::cancel_token(),
                )?;
                fs::write(subtitle, "")?;
                app.load_video_subtitles(&path);
                self.advance();
            }
            68 => {
                if !Self::at(app, &path, POSITION) || !self.stable() || !app.video.cues.is_empty() {
                    return Ok(false);
                }
                app.handle(Action::VideoSentenceRepeat(None, Some(3)), window, cx);
                ensure!(
                    app.video.sentence_repeat.is_some() && app.video.pending_start.is_some(),
                    "无字幕未进入三次等待"
                );
                app.handle(Action::Page("settings".into()), window, cx);
                ensure!(
                    app.video.sentence_repeat.is_some() && app.video.pending_start.is_none(),
                    "无字幕离页未停止请求或丢失模式"
                );
                app.handle(Action::Page("video".into()), window, cx);
                self.advance();
            }
            69 => {
                if !Self::at(app, &path, POSITION) || !self.stable() || !app.video.cues.is_empty() {
                    return Ok(false);
                }
                ensure!(
                    app.video.sentence_repeat.is_some()
                        && app.media.session.video_sentence().is_none()
                        && app
                            .video
                            .pending_start
                            .as_ref()
                            .is_some_and(|p| p.path == path && p.paused),
                    "无字幕页面往返没有保留三次等待/暂停意图"
                );
                self.record(app, "无字幕等待跨页后仍保持三次/只为当前视频暂停等待")?;
                video_subtitles::save(
                    &app.lib,
                    &path,
                    &[
                        Cue {
                            track: None,
                            start: 0.,
                            end: 4.,
                            text: "Before resume.".into(),
                        },
                        Cue {
                            track: None,
                            start: 4.,
                            end: 8.,
                            text: "Resume this sentence.".into(),
                        },
                        Cue {
                            track: None,
                            start: 8.,
                            end: 12.,
                            text: "After resume.".into(),
                        },
                    ],
                    &process::cancel_token(),
                )?;
                app.load_video_subtitles(&path);
                self.advance();
            }
            70 => {
                if !Self::paused_repeat_at(app, &path, POSITION) {
                    return Ok(false);
                }
                self.record(app, "无字幕跨页后迟到字幕恢复句内原位置三次且保持暂停")?;
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                self.assistant_before_keyboard = Some((
                    app.assistant.enabled,
                    app.assistant_open,
                    app.assistant.legacy,
                    app.value(crate::InputKey::Question, cx),
                ));
                app.open_assistant(window, cx);
                self.advance();
            }
            _ => unreachable!(),
        }
        Ok(false)
    }
}
