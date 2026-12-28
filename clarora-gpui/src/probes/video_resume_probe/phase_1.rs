//! Video resume probe stages 0..=33.
use super::*;

impl Probe {
    pub(super) fn step_phase_1(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
        path: PathBuf,
    ) -> Result<bool> {
        match self.stage {
            0 => {
                app.handle(Action::Page("video".into()), window, cx);
                self.advance();
            }
            1 => {
                let state = app.media.player.snapshot();
                if state.path != path.to_string_lossy() || state.duration < 11.9 || !state.paused {
                    return Ok(false);
                }
                app.handle(Action::SeekTo(POSITION), window, cx);
                self.advance();
            }
            2 => {
                if !Self::at(app, &path, POSITION) {
                    return Ok(false);
                }
                self.record(app, "视频停在6.4秒")?;
                window.focus(&app.focus, cx);
                self.seek_before = app.media.player.snapshot().position;
                ensure!(
                    app.handle_video_arrow_key(&Self::plain_key("right", false), window, cx),
                    "视频普通方向键未路由"
                );
                self.stage = 200;
                self.entered = Instant::now();
                return Ok(false);
            }
            200 => {
                if !self.stable() {
                    return Ok(false);
                }
                ensure!(
                    (app.media.player.snapshot().position - (self.seek_before + 2.)).abs() < 0.25,
                    "视频右方向键未前进2秒，实际位置={}",
                    app.media.player.snapshot().position
                );
                ensure!(
                    app.media.player.snapshot().paused,
                    "视频2秒跳转改变了暂停状态"
                );
                ensure!(
                    app.handle_video_arrow_key(&Self::plain_key("left", false), window, cx),
                    "视频普通左方向键未路由"
                );
                self.stage = 201;
                self.entered = Instant::now();
                return Ok(false);
            }
            201 => {
                if !self.stable() {
                    return Ok(false);
                }
                ensure!(
                    (app.media.player.snapshot().position - self.seek_before).abs() < 0.25,
                    "视频左方向键未后退2秒，实际位置={}",
                    app.media.player.snapshot().position
                );
                self.record(app, "普通左右键按2秒前后跳转")?;
                app.handle(Action::Page("settings".into()), window, cx);
                let saved: Value = serde_json::from_str(&app.lib.setting("last_video_position")?)?;
                ensure!(
                    (saved["position"].as_f64().unwrap_or(-1.) - POSITION).abs() < 0.18,
                    "切页保存的进度不正确"
                );
                app.handle(Action::Page("video".into()), window, cx);
                self.stage = 3;
                self.entered = Instant::now();
                return Ok(false);
            }
            3 => {
                if !self.stable() || !Self::at(app, &path, POSITION) || app.video.active != Some(1)
                {
                    return Ok(false);
                }
                self.record(app, "视频→设置→视频保留进度/暂停/字幕句")?;
                app.handle(Action::Page("listening".into()), window, cx);
                self.advance();
            }
            4 => {
                let state = app.media.player.snapshot();
                if app.audio.current_id.is_empty()
                    || state.duration < 7.9
                    || state.duration > 8.1
                    || !state.paused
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
                self.advance();
            }
            5 => {
                if (app.media.player.snapshot().position - 4.25).abs() > 0.18 {
                    return Ok(false);
                }
                app.handle(Action::Page("video".into()), window, cx);
                app.handle(Action::Page("meditation".into()), window, cx);
                app.handle(Action::Page("video".into()), window, cx);
                let saved: Value = serde_json::from_str(&app.lib.setting("last_video_position")?)?;
                ensure!(
                    (saved["position"].as_f64().unwrap_or(-1.) - POSITION).abs() < 0.18,
                    "快速切页把其他媒体位置写入视频书签：{saved}"
                );
                self.advance();
            }
            6 => {
                if !self.stable() || !Self::at(app, &path, POSITION) {
                    return Ok(false);
                }
                self.record(app, "音频4.25秒→视频→冥想→视频仍为6.4秒")?;
                app.lib.put("clip_cards",json!({"id":"resume-same-video-clip","audio_uri":path.to_string_lossy(),"start_ms":1000,"end_ms":2000,"en_text":"Same video clip.","zh_text":"同源片段"}))?;
                // Other scenarios can leave a valid clip ahead of this fixture.
                // Resume the intended clip by identity instead of relying on row order.
                let cards = app.lib.cards(app.due)?;
                let clip = cards
                    .iter()
                    .find(|card| card.id == "resume-same-video-clip")
                    .context("缺少同源视频片段测试卡")?;
                clarora_gpui::flashcard_resume::save(&app.lib, app.due, "clip", clip, 0)?;
                app.lib.set_setting("flashcard_filter", "clip")?;
                app.card_filter = "clip".into();
                app.handle(Action::Page("flashcard".into()), window, cx);
                self.advance();
            }
            7 => {
                let state = app.media.player.snapshot();
                if !app.cards_ready()
                    || app
                        .current_card()
                        .is_none_or(|c| c.id != "resume-same-video-clip")
                    || state.path != path.to_string_lossy()
                    || state.position < 0.95
                    || state.position > 2.2
                {
                    return Ok(false);
                }
                self.record(app, "闪卡实际加载同一视频的1–2秒片段")?;
                app.handle(Action::Page("video".into()), window, cx);
                self.advance();
            }
            8 => {
                if !self.stable() || !Self::at(app, &path, POSITION) {
                    return Ok(false);
                }
                self.record(app, "同源片段→视频恢复6.4秒并退出片段区间")?;
                app.handle(Action::Page("settings".into()), window, cx);
                app.lib.set_setting("last_video_position", "{broken")?;
                app.lib.set_setting("video_progress_v1", "{broken")?;
                app.handle(Action::Page("video".into()), window, cx);
                self.advance();
            }
            9 => {
                if !self.stable() || !Self::at(app, &path, 0.) {
                    return Ok(false);
                }
                self.record(app, "损坏进度安全回退到零")?;
                app.handle(Action::Page("settings".into()), window, cx);
                app.lib.set_setting(
                    "last_video_position",
                    &json!({"path":path,"position":-10.}).to_string(),
                )?;
                app.lib.set_setting("video_progress_v1", "")?;
                app.handle(Action::Page("video".into()), window, cx);
                self.advance();
            }
            10 => {
                if !self.stable() || !Self::at(app, &path, 0.) {
                    return Ok(false);
                }
                self.record(app, "负数进度安全回退到零")?;
                ensure!(app.open(other_video(&app.lib)), "无法选择第二个视频");
                app.handle(Action::Page("settings".into()), window, cx);
                app.lib.set_setting(
                    "last_video_position",
                    &json!({"path":path,"position":POSITION}).to_string(),
                )?;
                app.handle(Action::Page("video".into()), window, cx);
                self.advance();
            }
            11 => {
                if !self.stable() || !Self::at(app, &other_video(&app.lib), 0.) {
                    return Ok(false);
                }
                self.record(app, "第二个视频不套用第一视频的进度")?;
                app.video.auto_next_part = false;
                let series = bilibili::Series {
                    title: "Keyboard confirmation fixture".into(),
                    base: "https://www.bilibili.com/video/BV1xx411c7mD".into(),
                    requested: 0,
                    current: Some(0),
                    parts: vec![
                        bilibili::Part {
                            number: 1,
                            title: "First fixture".into(),
                            duration: 12.,
                            path: Some(path.clone()),
                        },
                        bilibili::Part {
                            number: 2,
                            title: "Next fixture".into(),
                            duration: 12.,
                            path: Some(other_video(&app.lib)),
                        },
                    ],
                };
                let existing_cues = video_subtitles::load(&app.lib, &path)?;
                let other_cues = video_subtitles::load(&app.lib, &other_video(&app.lib))?;
                for (index, part) in series.parts.iter().enumerate() {
                    if let Some(part_path) = &part.path {
                        clarora_gpui::video_source::Origin::from_bilibili_series(&series, index)?
                            .write_sidecar(part_path)?;
                    }
                }
                app.video.series = Some(series);
                ensure!(
                    app.open_at(path.clone(), 0., true),
                    "无法打开键盘确认夹具：{}",
                    app.status
                );
                if !existing_cues.is_empty() {
                    video_subtitles::save(
                        &app.lib,
                        &path,
                        &existing_cues,
                        &process::cancel_token(),
                    )?;
                    app.load_video_subtitles(&path);
                }
                if !other_cues.is_empty() {
                    let second_srt = video_subtitles::save(
                        &app.lib,
                        &other_video(&app.lib),
                        &other_cues,
                        &process::cancel_token(),
                    )?;
                    app.lib
                        .set_setting("inherit_fixture_subtitle", &second_srt)?;
                }
                let part_two = other_video(&app.lib);
                let part_two_key = video_progress::item_key(&app.video.collection, &part_two);
                app.video_progress.record(
                    part_two_key,
                    video_progress::Item {
                        position: 5.5,
                        completed: false,
                        sentence_repeat: None,
                        repeat_mode: 0,
                        reading: video_progress::Reading::default(),
                        updated_ms: 0,
                    },
                )?;
                app.video_progress.save(&app.lib)?;
                app.media.player.set("pause", "yes");
                self.advance();
            }
            12 => {
                if !Self::at(app, &path, 0.) || app.video.cues.len() != 3 {
                    return Ok(false);
                }
                window.focus(&app.focus, cx);
                // Free-form questions in the video AI panel must carry subtitle
                // background, not only the typed question.
                app.assistant.references.clear();
                app.ensure_video_question_context(window, cx)?;
                ensure!(
                    app.assistant.references.iter().any(|reference| {
                        reference.kind
                            == clarora_gpui::assistant::ReferenceKind::TranscriptBackground
                            && !reference.text.trim().is_empty()
                    }),
                    "视频 AI 自由提问缺少字幕背景"
                );
                app.assistant.references.clear();
                window.focus(&app.focus, cx);
                ensure!(
                    app.handle_video_arrow_key(&Self::key("right", false), window, cx),
                    "方向键未路由"
                );
                ensure!(app.video.part_confirmation.is_none(), "普通句子误弹切P确认");
                app.handle(Action::VideoSentenceRepeat(Some(2), Some(3)), window, cx);
                app.handle_video_arrow_key(&Self::plain_key("left", false), window, cx);
                ensure!(
                    app.video.sentence_repeat.is_some()
                        && app
                            .media
                            .session
                            .video_sentence()
                            .is_some_and(|s| s.total.is_some() && s.index == 1),
                    "普通左右键退出单句重复并回到正常播放"
                );
                app.handle(Action::VideoSentenceRepeat(Some(2), Some(3)), window, cx);
                // At the last sentence, plain right must still reach the
                // previous/next-video confirmation path, not silently stop.
                app.handle_video_arrow_key(&Self::plain_key("right", false), window, cx);
                ensure!(
                    app.video.part_confirmation.is_some()
                        && app.video.path.as_ref() == Some(&path)
                        && app.video.sentence_repeat.is_some(),
                    "单句重复末句普通右键不再提示切换下一个视频"
                );
                app.handle_video_arrow_key(&Self::key("escape", false), window, cx);
                app.handle_video_arrow_key(&Self::key("right", false), window, cx);
                ensure!(
                    app.video.part_confirmation.is_some() && app.video.path.as_ref() == Some(&path),
                    "首次右键未只提示"
                );
                ensure!(
                    app.media
                        .session
                        .video_sentence()
                        .is_some_and(|s| s.total.is_some() && s.index == 2),
                    "确认前清掉三遍模式"
                );
                self.record(app, "末句首次右方向键只弹确认/原P与三遍模式保留")?;
                for _ in 0..4 {
                    app.handle_video_arrow_key(&Self::key("right", true), window, cx);
                }
                ensure!(
                    app.video.part_confirmation.is_some() && app.video.path.as_ref() == Some(&path),
                    "长按重复事件误确认"
                );
                app.handle_video_arrow_key(&Self::key("escape", false), window, cx);
                ensure!(app.video.part_confirmation.is_none(), "Esc未取消");
                app.handle_video_arrow_key(&Self::key("right", false), window, cx);
                app.handle_video_arrow_key(&Self::key("left", false), window, cx);
                ensure!(
                    app.video.part_confirmation.is_none()
                        && app
                            .media
                            .session
                            .video_sentence()
                            .is_some_and(|s| s.total.is_some()),
                    "左键没有取消并继续三遍切句"
                );
                self.record(app, "普通右键切句/末句首次确认/长按不确认/Esc与左键取消")?;
                app.handle(Action::SeekTo(POSITION), window, cx);
                app.media.player.set("pause", "yes");
                self.advance();
            }
            13 => {
                if !Self::at(app, &path, POSITION) {
                    return Ok(false);
                }
                window.focus(&app.focus, cx);
                let cues = app.video.cues.clone();
                app.video.set_cues(vec![]);
                app.handle_video_arrow_key(&Self::key("right", false), window, cx);
                ensure!(app.video.part_confirmation.is_none(), "无字幕误确认");
                app.video.set_cues(cues);
                app.handle(Action::VideoSentenceRepeat(Some(2), Some(3)), window, cx);
                let busy_task = app.tasks.foreground.begin(TaskScope::Material)?;
                app.handle_video_arrow_key(&Self::key("right", false), window, cx);
                ensure!(app.video.part_confirmation.is_none(), "任务忙仍弹切P确认");
                app.tasks.foreground.abort();
                drop(busy_task);
                app.handle_video_arrow_key(&Self::key("right", false), window, cx);
                ensure!(app.video.part_confirmation.is_some(), "忙碌结束后未可确认");
                app.handle(Action::Page("settings".into()), window, cx);
                ensure!(app.video.part_confirmation.is_none(), "切栏目保留旧确认");
                ensure!(
                    app.video.sentence_repeat.is_some()
                        && app.media.session.video_sentence().is_none()
                        && app.video.pending_start.is_none(),
                    "切栏目应保留三次选择并停止当前视频请求"
                );
                app.handle(Action::Page("video".into()), window, cx);
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                self.advance();
            }
            14 => {
                if !self.stable()
                    || app.media.player.snapshot().path != path.to_string_lossy()
                    || app.video.cues.len() != 3
                {
                    return Ok(false);
                }
                window.focus(&app.focus, cx);
                app.handle(Action::VideoSentenceRepeat(Some(2), Some(3)), window, cx);
                app.handle_video_arrow_key(&Self::plain_key("left", false), window, cx);
                ensure!(
                    app.video.sentence_repeat.is_some()
                        && app
                            .media
                            .session
                            .video_sentence()
                            .is_some_and(|s| s.total.is_some() && s.index == 1),
                    "普通左右键退出单句重复并回到正常播放"
                );
                app.handle(Action::VideoSentenceRepeat(Some(2), Some(3)), window, cx);
                // At the last sentence, plain right must still reach the
                // previous/next-video confirmation path, not silently stop.
                app.handle_video_arrow_key(&Self::plain_key("right", false), window, cx);
                ensure!(
                    app.video.part_confirmation.is_some()
                        && app.video.path.as_ref() == Some(&path)
                        && app.video.sentence_repeat.is_some(),
                    "单句重复末句普通右键不再提示切换下一个视频"
                );
                app.handle_video_arrow_key(&Self::key("escape", false), window, cx);
                app.handle_video_arrow_key(&Self::key("right", false), window, cx);
                let original = app.video.series.as_ref().unwrap().base.clone();
                app.video.series.as_mut().unwrap().base =
                    "https://www.bilibili.com/video/BV1yy411c7mD".into();
                app.handle_video_arrow_key(&Self::key("right", false), window, cx);
                ensure!(
                    app.video.path.as_ref() == Some(&path),
                    "选集变化后确认了旧目标"
                );
                app.video.series.as_mut().unwrap().base = original;
                app.handle(Action::VideoCancelPart, window, cx);
                app.handle_video_arrow_key(&Self::key("right", false), window, cx);
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.focus(window, cx));
                ensure!(
                    !app.handle_video_arrow_key(&Self::key("right", false), window, cx),
                    "编辑输入时触发了切P"
                );
                window.focus(&app.focus, cx);
                app.handle(Action::VideoCancelPart, window, cx);
                self.record(app, "无字幕/任务忙/切页/换选集/输入焦点不会误切下一P")?;
                let mut cues = app.video.cues.clone();
                cues[2].end = cues[2].start + 0.04;
                app.video.set_cues(cues);
                app.handle(Action::VideoSentenceRepeat(Some(2), Some(3)), window, cx);
                self.advance();
            }
            15 => {
                let state = app.media.player.snapshot();
                if !state.paused || !state.sentence_repeat.as_ref().is_some_and(|s| s.finished) {
                    return Ok(false);
                }
                window.focus(&app.focus, cx);
                app.handle_video_arrow_key(&Self::key("right", false), window, cx);
                ensure!(
                    app.video.part_confirmation.is_some(),
                    "三遍结束后无法弹确认"
                );
                app.handle_video_arrow_key(&Self::key("right", false), window, cx);
                ensure!(
                    app.video.part_confirmation.is_none()
                        && app.video.path.as_ref() == Some(&other_video(&app.lib)),
                    "第二次右键未切缓存下一P"
                );
                ensure!(
                    app.media.session.video_sentence().is_none()
                        && app.video.sentence_repeat.is_some(),
                    "切P未区分旧循环与三次模式"
                );
                self.advance();
            }
            16 => {
                let state = app.media.player.snapshot();
                if state.path != other_video(&app.lib).to_string_lossy()
                    || state.duration < 11.9
                    || state.paused
                    || !app
                        .media
                        .session
                        .video_sentence()
                        .is_some_and(|s| s.total.is_some() && s.index == 0)
                    || state
                        .sentence_repeat
                        .as_ref()
                        .is_none_or(|s| s.total_plays != Some(3))
                {
                    return Ok(false);
                }
                ensure!(
                    app.media
                        .session
                        .video_sentence()
                        .is_some_and(|s| padded_range(s, 0.3, 0.34)),
                    "新P套用了上一P的范围或没有跳过无效首句"
                );
                ensure!(
                    app.video.series.as_ref().and_then(|s| s.current) == Some(1)
                        && !state.paused
                        && state.position < 1.2,
                    "右键跨P沿用了旧进度或仍暂停：position={} paused={}",
                    state.position,
                    state.paused
                );
                self.record(app, "末句播完三遍/再次独立右键实际打开并播放缓存下一P")?;
                self.record(app, "新P异步载入后继承三次/第一条有效字幕/新请求范围")?;
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                app.video.set_cues(vec![Cue {
                    track: None,
                    start: 0.,
                    end: 12.,
                    text: "Last part.".into(),
                }]);
                window.focus(&app.focus, cx);
                app.handle_video_arrow_key(&Self::key("right", false), window, cx);
                app.handle_video_arrow_key(&Self::key("right", false), window, cx);
                ensure!(
                    app.video.part_confirmation.is_none()
                        && app.video.path.as_ref() == Some(&other_video(&app.lib)),
                    "末P误弹下一P或越界"
                );
                self.record(app, "整个选集最后P不弹无效确认/不越界")?;
                app.handle(Action::VideoSentenceRepeat(Some(0), Some(3)), window, cx);
                ensure!(app.open(path.clone()), "快速切视频失败");
                ensure!(app.open(other_video(&app.lib)), "快速切回下一视频失败");
                app.handle(Action::Play, window, cx);
                ensure!(
                    app.video
                        .pending_start
                        .as_ref()
                        .is_some_and(|pending| pending.paused)
                        || app.media.player.snapshot().paused,
                    "准备期间暂停被自动播放覆盖"
                );
                self.advance();
            }
            17 => {
                let state = app.media.player.snapshot();
                if state.path != other_video(&app.lib).to_string_lossy()
                    || !app
                        .media
                        .session
                        .video_sentence()
                        .is_some_and(|s| s.total.is_some() && s.index == 0)
                    || state
                        .sentence_repeat
                        .as_ref()
                        .is_none_or(|s| s.total_plays != Some(3))
                {
                    return Ok(false);
                }
                ensure!(
                    app.video.sentence_repeat.is_some(),
                    "快速换片后三次模式丢失"
                );
                self.record(app, "快速换片只采用当前字幕/暂停意图保留三次")?;
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                ensure!(app.video.sentence_repeat.is_none(), "停止后模式仍选中");
                app.handle(Action::SelectPart(0), window, cx);
                self.advance();
            }
            18 => {
                if app.media.player.snapshot().path != path.to_string_lossy()
                    || app.video.cues.len() != 3
                    || !self.stable()
                {
                    return Ok(false);
                }
                ensure!(
                    app.video.sentence_repeat.is_none()
                        && app.media.session.video_sentence().is_none(),
                    "关闭后切P重新打开三次"
                );
                self.record(app, "主动停止后切P不恢复三次")?;
                app.handle(Action::VideoSentenceRepeat(Some(0), Some(3)), window, cx);
                fs::write(app.lib.setting("inherit_fixture_subtitle")?, "")?;
                ensure!(app.open(other_video(&app.lib)), "无字幕夹具无法打开");
                self.advance();
            }
            19 => {
                let state = app.media.player.snapshot();
                if state.path != other_video(&app.lib).to_string_lossy() || !self.stable() {
                    return Ok(false);
                }
                ensure!(
                    app.video.sentence_repeat.is_some()
                        && app.media.session.video_sentence().is_none()
                        && state.paused,
                    "无字幕没有保留等待模式/错误播放旧循环"
                );
                self.record(app, "无字幕下一视频暂停等待/模式保留")?;
                video_subtitles::save(
                    &app.lib,
                    &other_video(&app.lib),
                    &[
                        Cue {
                            track: None,
                            start: 0.4,
                            end: 0.44,
                            text: "Arrived later".into(),
                        },
                        Cue {
                            track: None,
                            start: 1.2,
                            end: 1.24,
                            text: "Later last".into(),
                        },
                    ],
                    &process::cancel_token(),
                )?;
                app.load_video_subtitles(&other_video(&app.lib));
                self.advance();
            }
            20 => {
                let state = app.media.player.snapshot();
                if !app
                    .media
                    .session
                    .video_sentence()
                    .is_some_and(|s| s.total.is_some() && padded_range(s, 0.4, 0.44))
                    || state
                        .sentence_repeat
                        .as_ref()
                        .is_none_or(|s| s.total_plays != Some(3))
                {
                    return Ok(false);
                }
                self.record(app, "字幕稍后载入自动从首个有效句恢复三次")?;
                let series = app.video.series.clone().context("异步夹具无选集")?;
                let origin = app.media.session.revision();
                let target = path.clone();
                app.begin("本机异步切P夹具", move |_, _, _| {
                    Ok(Outcome::PartVideo {
                        series,
                        index: 0,
                        path: target,
                        target: None,
                        origin,
                        from_end: false,
                        resume: false,
                        group: String::new(),
                    })
                });
                self.advance();
            }
            21 => {
                let state = app.media.player.snapshot();
                if app.tasks.foreground.is_running()
                    || state.path != path.to_string_lossy()
                    || !app
                        .media
                        .session
                        .video_sentence()
                        .is_some_and(|s| s.total.is_some() && s.index == 0)
                    || state
                        .sentence_repeat
                        .as_ref()
                        .is_none_or(|s| s.total_plays != Some(3))
                {
                    return Ok(false);
                }
                self.record(app, "异步PartVideo结果到达后仍建立新视频三次循环")?;
                let series = app.video.series.clone().unwrap();
                let origin = app.media.session.revision();
                let target = other_video(&app.lib);
                app.begin("本机取消结果夹具", move |_, _, _| {
                    Ok(Outcome::PartVideo {
                        series,
                        index: 1,
                        path: target,
                        target: None,
                        origin,
                        from_end: false,
                        resume: false,
                        group: String::new(),
                    })
                });
                app.tasks
                    .foreground
                    .cancel_token()
                    .unwrap()
                    .store(true, Ordering::SeqCst);
                self.advance();
            }
            22 => {
                if app.tasks.foreground.is_running() {
                    return Ok(false);
                }
                ensure!(
                    app.video.sentence_repeat.is_some() && app.video.path.as_ref() == Some(&path),
                    "取消异步切P清掉原模式或切错视频"
                );
                self.record(app, "取消异步切P保留原视频和三次模式")?;
                let series = app.video.series.clone().unwrap();
                let origin = app.media.session.revision();
                let target = other_video(&app.lib);
                app.begin("本机迟到结果夹具", move |_, _, _| {
                    Ok(Outcome::PartVideo {
                        series,
                        index: 1,
                        path: target,
                        target: None,
                        origin,
                        from_end: false,
                        resume: false,
                        group: String::new(),
                    })
                });
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                self.advance();
            }
            23 => {
                let state = app.media.player.snapshot();
                if app.tasks.foreground.is_running()
                    || state.path != other_video(&app.lib).to_string_lossy()
                    || app.video.cues.len() != 2
                    || !self.stable()
                {
                    return Ok(false);
                }
                ensure!(
                    app.video.sentence_repeat.is_none()
                        && app.media.session.video_sentence().is_none(),
                    "异步迟到结果恢复了用户关闭的模式"
                );
                self.record(app, "准备期间主动停止三次不被异步结果重新打开")?;
                window.focus(&app.focus, cx);
                app.handle(Action::VideoSentenceRepeat(Some(0), Some(3)), window, cx);
                app.handle_video_arrow_key(&Self::key("left", false), window, cx);
                ensure!(
                    app.video.part_confirmation.is_some()
                        && app.video.path.as_ref() == Some(&other_video(&app.lib)),
                    "首句第一次左键未只提示上一P：repeat={:?} session={:?} path={:?} status={}",
                    app.video.sentence_repeat,
                    app.media.session.video_sentence(),
                    app.video.path,
                    app.status
                );
                for _ in 0..4 {
                    app.handle_video_arrow_key(&Self::key("left", true), window, cx);
                }
                ensure!(
                    app.video.part_confirmation.is_some()
                        && app.video.path.as_ref() == Some(&other_video(&app.lib)),
                    "左键长按误切上一P"
                );
                self.record(app, "首句左键提示上一P/长按不确认/三次模式保留")?;
                app.handle_video_arrow_key(&Self::key("escape", false), window, cx);
                ensure!(app.video.part_confirmation.is_none(), "左侧确认Esc未取消");
                app.handle_video_arrow_key(&Self::key("left", false), window, cx);
                app.handle_video_arrow_key(&Self::key("right", false), window, cx);
                ensure!(
                    app.video.part_confirmation.is_none()
                        && app
                            .media
                            .session
                            .video_sentence()
                            .is_some_and(|s| s.index == 1),
                    "右键未取消上一P确认并切下一句"
                );
                app.handle_video_arrow_key(&Self::key("left", false), window, cx);
                ensure!(
                    app.media
                        .session
                        .video_sentence()
                        .is_some_and(|s| s.index == 0)
                        && app.video.part_confirmation.is_none(),
                    "普通左键误弹跨P确认"
                );
                self.record(app, "上一P确认反向取消/非首句左键仍切上一句")?;
                let busy_task = app.tasks.foreground.begin(TaskScope::Material)?;
                app.handle_video_arrow_key(&Self::key("left", false), window, cx);
                ensure!(app.video.part_confirmation.is_none(), "任务忙仍弹上一P确认");
                app.tasks.foreground.abort();
                drop(busy_task);
                // The previous-part scenario below starts from normal mode; leaving
                // the sentence repeat active makes the next stage depend on whether
                // the completed repeat was already cleared.
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                ensure!(
                    app.video.sentence_repeat.is_none(),
                    "停止三次后仍保留逐句重复"
                );
                app.handle(Action::SeekTo(0.), window, cx);
                app.media.player.set("pause", "yes");
                self.advance();
            }
            24 => {
                if !Self::at(app, &other_video(&app.lib), 0.) {
                    return Ok(false);
                }
                window.focus(&app.focus, cx);
                app.handle_video_arrow_key(&Self::key("left", false), window, cx);
                ensure!(
                    app.video.part_confirmation.is_some(),
                    "首句之前静音没有上一P入口"
                );
                app.handle_video_arrow_key(&Self::key("left", false), window, cx);
                ensure!(
                    app.video.path.as_ref() == Some(&path) && app.video.part_confirmation.is_none(),
                    "第二次左键未回上一P"
                );
                self.advance();
            }
            25 => {
                if app.media.player.snapshot().path != path.to_string_lossy()
                    || app.video.cues.len() != 3
                    || !self.stable()
                    || app.video.pending_start.is_some()
                {
                    return Ok(false);
                }
                ensure!(
                    app.video.sentence_repeat.is_none(),
                    "普通模式回上一P误启用三次"
                );
                let state = app.media.player.snapshot();
                ensure!(
                    state.position >= 7.95 && state.position < 10.,
                    "普通模式回上一P没有从末句8秒开头播放：position={} paused={} load_revision={} session_rev={} pending={:?} repeat={:?} session={:?} status={}",
                    state.position,
                    state.paused,
                    state.load_revision,
                    app.media.session.revision(),
                    app.video
                        .pending_start
                        .as_ref()
                        .map(|p| (p.revision, p.from_end, p.seek_to)),
                    app.video.sentence_repeat,
                    app.media
                        .session
                        .video_sentence()
                        .map(|s| (s.index, s.range, s.total)),
                    app.status
                );
                // The pending start unpauses through the player message queue;
                // wait for that command instead of asserting in the same frame.
                if state.paused {
                    return Ok(false);
                }
                self.record(app, "普通模式两次左键回上一P从最后一句播放")?;
                app.handle(Action::VideoSentenceRepeat(Some(0), Some(3)), window, cx);
                window.focus(&app.focus, cx);
                app.handle_video_arrow_key(&Self::key("left", false), window, cx);
                app.handle_video_arrow_key(&Self::key("left", false), window, cx);
                ensure!(
                    app.video.part_confirmation.is_none() && app.video.path.as_ref() == Some(&path),
                    "整个选集首P左键越界"
                );
                self.record(app, "整个选集第一P左键不越界")?;
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                app.handle(Action::SelectPart(1), window, cx);
                self.advance();
            }
            26 => {
                if app.media.player.snapshot().path != other_video(&app.lib).to_string_lossy()
                    || app.video.cues.len() != 2
                {
                    return Ok(false);
                }
                app.handle(Action::VideoSentenceRepeat(Some(0), Some(3)), window, cx);
                window.focus(&app.focus, cx);
                app.handle_video_arrow_key(&Self::key("left", false), window, cx);
                app.handle_video_arrow_key(&Self::key("left", false), window, cx);
                self.advance();
            }
            27 => {
                let state = app.media.player.snapshot();
                if state.path != path.to_string_lossy()
                    || state.paused
                    || !app.media.session.video_sentence().is_some_and(|s| {
                        s.total.is_some() && s.index == 2 && padded_range(s, 8., 12.)
                    })
                    || state
                        .sentence_repeat
                        .as_ref()
                        .is_none_or(|s| s.total_plays != Some(3))
                {
                    return Ok(false);
                }
                ensure!(
                    app.video.series.as_ref().and_then(|s| s.current) == Some(0),
                    "上一P媒体与序号不一致"
                );
                self.record(app, "三次模式左键回上一P从末句建立三次循环")?;
                let series = app.video.series.clone().unwrap();
                let origin = app.media.session.revision();
                let target = other_video(&app.lib);
                app.begin("异步末句夹具", move |_, _, _| {
                    Ok(Outcome::PartVideo {
                        series,
                        index: 1,
                        path: target,
                        target: None,
                        origin,
                        from_end: true,
                        resume: false,
                        group: String::new(),
                    })
                });
                self.advance();
            }
            28 => {
                let state = app.media.player.snapshot();
                if app.tasks.foreground.is_running()
                    || state.path != other_video(&app.lib).to_string_lossy()
                    || !app.media.session.video_sentence().is_some_and(|s| {
                        s.total.is_some() && s.index == 1 && padded_range(s, 1.2, 1.24)
                    })
                    || state
                        .sentence_repeat
                        .as_ref()
                        .is_none_or(|s| s.total_plays != Some(3))
                {
                    return Ok(false);
                }
                self.record(app, "异步PartVideo结果携带末句意图/三次重新计数")?;
                app.handle(Action::VideoStopSentenceRepeat, window, cx);
                let series = app.video.series.clone().unwrap();
                let origin = app.media.session.revision();
                let target = path.clone();
                app.begin("普通异步末句夹具", move |_, _, _| {
                    Ok(Outcome::PartVideo {
                        series,
                        index: 0,
                        path: target,
                        target: None,
                        origin,
                        from_end: true,
                        resume: false,
                        group: String::new(),
                    })
                });
                self.advance();
            }
            29 => {
                let state = app.media.player.snapshot();
                if app.tasks.foreground.is_running()
                    || state.path != path.to_string_lossy()
                    || state.position < 7.95
                    || !self.stable()
                {
                    return Ok(false);
                }
                ensure!(
                    app.video.sentence_repeat.is_none()
                        && state.position >= 7.95
                        && state.position < 11.8,
                    "普通异步末句定位错误：position={} paused={}",
                    state.position,
                    state.paused
                );
                self.record(app, "普通模式异步切P也从末句开头播放")?;
                let srt = video_subtitles::save(
                    &app.lib,
                    &other_video(&app.lib),
                    &[Cue {
                        track: None,
                        start: 0.,
                        end: 1.,
                        text: "Temporary".into(),
                    }],
                    &process::cancel_token(),
                )?;
                fs::write(srt, "")?;
                app.handle(Action::SelectPartAtEnd(1), window, cx);
                self.advance();
            }
            30 => {
                let state = app.media.player.snapshot();
                if state.path != other_video(&app.lib).to_string_lossy() || !self.stable() {
                    return Ok(false);
                }
                ensure!(
                    state.paused
                        && app.video.sentence_repeat.is_none()
                        && app.video.pending_start.as_ref().is_some_and(|p| p.from_end),
                    "无字幕时未暂停等待末句"
                );
                self.record(app, "普通模式无字幕上一P等待末句定位")?;
                app.handle(Action::Play, window, cx);
                video_subtitles::save(
                    &app.lib,
                    &other_video(&app.lib),
                    &[
                        Cue {
                            track: None,
                            start: 0.2,
                            end: 0.3,
                            text: "First".into(),
                        },
                        Cue {
                            track: None,
                            start: 2.,
                            end: 2.1,
                            text: "Last valid".into(),
                        },
                        Cue {
                            track: None,
                            start: 13.,
                            end: 14.,
                            text: "Outside duration".into(),
                        },
                    ],
                    &process::cancel_token(),
                )?;
                app.load_video_subtitles(&other_video(&app.lib));
                self.advance();
            }
            31 => {
                if !Self::at(app, &other_video(&app.lib), 2.) || app.video.pending_start.is_some() {
                    return Ok(false);
                }
                ensure!(app.video.sentence_repeat.is_none(), "普通末句定位变成三次");
                self.record(app, "字幕迟到后定位最后有效句/跳过越界尾句/暂停意图保留")?;
                ensure!(app.open_part_video(path.clone(), true), "末句夹具打开失败");
                ensure!(app.open(other_video(&app.lib)), "快速换片失败");
                self.advance();
            }
            32 => {
                let state = app.media.player.snapshot();
                if state.path != other_video(&app.lib).to_string_lossy() || !self.stable() {
                    return Ok(false);
                }
                ensure!(
                    app.video.pending_start.is_none() && state.position < 2.,
                    "快速换片被旧末句定位覆盖"
                );
                self.record(app, "快速换片取消旧末句定位/普通切集仍从头播放")?;
                ensure!(app.open(path.clone()), "音轨夹具打开失败");
                app.media.player.set("pause", "yes");
                self.advance();
            }
            33 => {
                if !Self::at(app, &path, 0.) || app.video.cues.len() != 3 {
                    return Ok(false);
                }
                app.handle(Action::VideoSentenceRepeat(Some(1), Some(3)), window, cx);
                self.advance();
            }
            _ => unreachable!(),
        }
        Ok(false)
    }
}
