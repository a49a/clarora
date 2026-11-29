//! Actual AppView navigation with isolated SQLite and real libmpv decoding.
//! Failure scenarios were recorded before implementation in the task artifacts.
use super::*;

const POSITION: f64 = 6.4;
fn video(lib: &Library) -> PathBuf {
    lib.root.join("media").join("resume-video.mp4")
}
fn other_video(lib: &Library) -> PathBuf {
    lib.root.join("media").join("resume-other.mp4")
}
fn series_b_video(lib: &Library) -> PathBuf {
    lib.root.join("media").join("resume-series-b.mp4")
}
fn transcript_video(lib: &Library) -> PathBuf {
    lib.root.join("media").join("resume-transcript.mp4")
}
fn fresh_download_video(lib: &Library) -> PathBuf {
    lib.root.join("media").join("fresh-no-subtitle.mp4")
}

pub(super) fn prepare(lib: &Library) -> Result<()> {
    let path = video(lib);
    process::run(
        &process::tool("ffmpeg")?,
        &[
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=15",
            "-t",
            "12",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-an",
            "-y",
        ]
        .into_iter()
        .map(String::from)
        .chain([path.to_string_lossy().into_owned()])
        .collect::<Vec<_>>(),
        &process::cancel_token(),
        Duration::from_secs(30),
    )?;
    fs::copy(&path, other_video(lib))?;
    fs::copy(&path, series_b_video(lib))?;
    fs::copy(&path, transcript_video(lib))?;
    let mut collection = video_library::Collection::load(lib)?;
    let ids = collection.add(std::slice::from_ref(&path), None)?;
    collection.select(&ids[0])?;
    collection.save(lib)?;
    video_subtitles::save(
        lib,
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
    let second_srt = video_subtitles::save(
        lib,
        &other_video(lib),
        &[
            Cue {
                track: None,
                start: 0.3,
                end: 0.34,
                text: "First valid cue".into(),
            },
            Cue {
                track: None,
                start: 1.2,
                end: 1.24,
                text: "Last cue".into(),
            },
        ],
        &process::cancel_token(),
    )?;
    lib.set_setting("inherit_fixture_subtitle", &second_srt)?;
    Ok(())
}

pub(super) struct Probe {
    out: PathBuf,
    stage: usize,
    entered: Instant,
    cases: Vec<Value>,
    assistant_before_keyboard: Option<(bool, bool, bool, String)>,
    keyboard_position: f64,
    seek_before: f64,
    timeline_request: u64,
    fullscreen_edit_stage: u8,
    fullscreen_edit_started: Instant,
    frozen_transcript: Option<String>,
    reanchor_text: Option<String>,
    blind_repeat_started: bool,
}
impl Probe {
    pub(super) fn new(out: &Path) -> Self {
        Self {
            out: out.into(),
            stage: 0,
            entered: Instant::now(),
            cases: vec![],
            assistant_before_keyboard: None,
            keyboard_position: 0.,
            seek_before: 0.,
            timeline_request: 0,
            fullscreen_edit_stage: 0,
            fullscreen_edit_started: Instant::now(),
            frozen_transcript: None,
            reanchor_text: None,
            blind_repeat_started: false,
        }
    }
    fn series(
        title: &str,
        base: &str,
        path: &Path,
        count: usize,
        prefix: &str,
    ) -> bilibili::Series {
        bilibili::Series {
            title: title.into(),
            base: base.into(),
            requested: 0,
            current: Some(0),
            parts: (0..count)
                .map(|index| bilibili::Part {
                    number: index as u32 + 1,
                    title: format!("{prefix}{}", index + 1),
                    duration: 12.,
                    path: (index == 0).then(|| path.to_path_buf()),
                })
                .collect(),
        }
    }
    fn saved_parts_anchor(
        app: &AppView,
        series: &bilibili::Series,
    ) -> Option<video_progress::PartsAnchor> {
        video_progress::Progress::load(&app.lib).parts_anchor(&video_progress::series_key(series))
    }
    fn parts_ready(app: &mut AppView, window: &Window, cx: &mut Context<AppView>) -> bool {
        if app.video.tab != 1 {
            // Cue loading resets the panel to the subtitle tab; open the part
            // panel again before checking its restored offset.
            app.video.tab = 1;
            cx.notify();
            Self::draw(window, cx);
            return false;
        }
        if app.video.parts_scroll.0.borrow().last_item_size.is_none() {
            Self::draw(window, cx);
            return false;
        }
        true
    }
    fn advance(&mut self) {
        self.stage += 1;
        self.entered = Instant::now();
    }
    fn record(&mut self, app: &AppView, name: &str) -> Result<()> {
        let state = app.media.player.snapshot();
        self.cases.push(json!({"case":name,"passed":true,"path":state.path,"position":state.position,"duration":state.duration,"paused":state.paused,"error":state.error,"page":app.page,"bookmark":app.lib.setting("last_video_position")?,"part_confirmation":app.video.part_confirmation.is_some(),"series_current":app.video.series.as_ref().and_then(|s| s.current),"triple_sentence":app.media.session.video_sentence().filter(|s| s.total.is_some()).map(|s| s.index),"repeat_three":app.video.sentence_repeat.is_some(),"sentence_repeat":state.sentence_repeat.as_ref().map(|r|json!({"request":r.request_id,"current":r.current_play,"total":r.total_plays,"finished":r.finished,"start":r.start,"end":r.end})),"sentence_range":app.media.session.video_sentence().map(|session|json!({"index":session.index,"start":session.range.0,"end":session.range.1,"total":session.total})),"pending_video_start":app.video.pending_start.as_ref().map(|p|json!({"path":p.path,"paused":p.paused,"from_end":p.from_end,"selected_time":p.selected_time}))}));
        self.report(None, None)
    }
    fn report(&self, passed: Option<bool>, error: Option<String>) -> Result<()> {
        fs::write(
            self.out.join("video-resume-report.json"),
            serde_json::to_vec_pretty(
                &json!({"passed":passed,"error":error,"stage":self.stage,"cases":self.cases,"actual_appview_handlers":true,"actual_libmpv":true,"audio_device":"null","mouse_keyboard_visual_verified":false,"independent_review":false}),
            )?,
        )?;
        Ok(())
    }
    fn at(app: &AppView, path: &Path, position: f64) -> bool {
        let state = app.media.player.snapshot();
        state.path == path.to_string_lossy()
            && state.duration > 11.9
            && state.paused
            && state.error.is_empty()
            && state.frame.is_some()
            && (state.position - position).abs() < 0.18
    }
    fn at_part(app: &AppView, path: &Path) -> bool {
        let state = app.media.player.snapshot();
        state.path == path.to_string_lossy() && state.duration > 11.9 && state.error.is_empty()
    }
    fn stable(&self) -> bool {
        self.entered.elapsed() >= Duration::from_millis(500)
    }
    pub(super) fn step(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        let result = self.check(app, window, cx);
        if let Err(error) = &result {
            let _ = self.report(Some(false), Some(format!("{error:#}")));
        }
        result
    }
    fn check(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        let stage_timeout = if self.stage == 98 { 25 } else { 8 };
        ensure!(
            self.stage == 0 || self.entered.elapsed() < Duration::from_secs(stage_timeout),
            "视频恢复阶段{}超时，实际位置={}，错误={}",
            self.stage,
            app.media.player.snapshot().position,
            app.media.player.snapshot().error
        );
        let path = video(&app.lib);
        if app.page == "video" {
            // Hidden windows do not receive normal layout paints. Explicitly
            // request real decoded frames while checking navigation handlers.
            app.media.player.set_video_target(320, 180, true);
        }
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
                window.focus(&app.focus);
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
                app.video.series = Some(bilibili::Series {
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
                });
                ensure!(app.open(path.clone()), "无法打开键盘确认夹具");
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
                window.focus(&app.focus);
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
                window.focus(&app.focus);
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
                window.focus(&app.focus);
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
                app.inputs["question"].update(cx, |state, cx| state.focus(window, cx));
                ensure!(
                    !app.handle_video_arrow_key(&Self::key("right", false), window, cx),
                    "编辑输入时触发了切P"
                );
                window.focus(&app.focus);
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
                window.focus(&app.focus);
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
                window.focus(&app.focus);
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
                window.focus(&app.focus);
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
                window.focus(&app.focus);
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
                window.focus(&app.focus);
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
                window.focus(&app.focus);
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
                    app.value("question", cx),
                ));
                app.open_assistant(window, cx);
                self.advance();
            }
            71 => {
                if app.chat.is_loading() || app.chat.context != clarora_gpui::assistant::CONTEXT {
                    return Ok(false);
                }
                app.set("question", "KeyboardProbe", window, cx);
                app.inputs["question"].update(cx, |state, cx| state.focus(window, cx));
                self.keyboard_position = app.media.player.snapshot().position;
                Self::dispatch_plain_keys(window, cx, &["right", "left", "space"]);
                self.advance();
            }
            72 => {
                if !self.stable() {
                    return Ok(false);
                }
                let state = app.media.player.snapshot();
                let input_focused = app.inputs["question"]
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
                    app.value("question", cx)
                );
                ensure!(
                    app.value("question", cx).contains(' '),
                    "空格没有进入真实输入框"
                );
                self.record(app, "真实键盘路由/问题输入框左右与空格不控制视频")?;
                app.inputs["question"].update(cx, |state, cx| {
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
                app.inputs["question"].update(cx, |state, cx| state.unmark_text(window, cx));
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
                app.inputs["question"].update(cx, |state, cx| state.focus(window, cx));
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
                app.inputs["question"].update(cx, |state, cx| state.focus(window, cx));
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
                app.inputs["question"].update(cx, |state, cx| state.focus(window, cx));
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
                app.inputs["question"].update(cx, |state, cx| state.focus(window, cx));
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
                match self.fullscreen_edit_stage {
                    0 => {
                        ensure!(app.assistant_open, "fullscreen assistant was not open");
                        app.video.fullscreen = true;
                        app.assistant.offer = None;
                        app.set("question", "before REMOVE after", window, cx);
                        window.focus(&app.focus);
                        Self::draw(window, cx);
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
                        let selection = app.inputs["question"]
                            .update(cx, |state, cx| state.selected_text_range(false, window, cx));
                        ensure!(
                            selection.as_ref().is_some_and(|s| s.range == (7..13))
                                && app.inputs["question"]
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
                            app.value("question", cx) == "before  after"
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
                app.inputs["question"].update(cx, |state, cx| state.focus(window, cx));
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
                    app.set("question", question, window, cx);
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
                app.video.series = Some(bilibili::Series {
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
                });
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
            107 => {
                app.handle(Action::Page("video".into()), window, cx);
                self.advance();
            }
            108 => {
                if !self.stable()
                    || !Self::at(app, &path, 8.5)
                    || app.video.pending_start.is_some()
                    || app.video.cues.len() != 3
                {
                    return Ok(false);
                }
                ensure!(
                    app.video.tab == 1
                        && app.video.active == Some(2)
                        && !app.video.follow
                        && app.video.scroll.logical_scroll_top().item_ix == 0,
                    "字幕页签/播放句/手动滚动未恢复：tab={} active={:?} follow={} top={} cues={} restore={:?}",
                    app.video.tab,
                    app.video.active,
                    app.video.follow,
                    app.video.scroll.logical_scroll_top().item_ix,
                    app.video.cues.len(),
                    app.video.reading_restore
                );
                self.record(app, "切回视频恢复英文字幕页签、播放句和手动滚动位置")?;
                app.media.player.set("pause", "no");
                app.handle(Action::SeekTo(11.8), window, cx);
                self.advance();
            }
            109 => {
                let key = video_progress::item_key(&app.video.collection, &path);
                let done = video_progress::Progress::load(&app.lib)
                    .get(&key)
                    .is_some_and(|item| item.completed);
                if !done {
                    return Ok(false);
                }
                self.record(app, "播放到结尾自动标记已播完")?;
                app.handle(Action::Page("settings".into()), window, cx);
                self.advance();
            }
            110 => {
                app.handle(Action::Page("video".into()), window, cx);
                self.advance();
            }
            111 => {
                if !self.stable()
                    || !Self::at(app, &path, 0.)
                    || app.video.cues.len() != 3
                    || app.video.pending_start.is_some()
                {
                    return Ok(false);
                }
                let active = app.video.collection.active().context("视频收藏丢失")?;
                ensure!(
                    app.resume_state(active) == video_progress::Resume::Replay,
                    "播完的视频没有显示重播状态"
                );
                self.record(app, "播完的视频重开显示重播并从 00:00 开始")?;
                app.handle(Action::VideoSentenceRepeat(Some(1), Some(3)), window, cx);
                app.handle(Action::VideoTimelineSeek(4.8), window, cx);
                self.advance();
            }
            112 => {
                let state = app.media.player.snapshot();
                if (state.position - 4.8).abs() > 0.18
                    || app
                        .media
                        .session
                        .video_sentence()
                        .is_none_or(|session| session.index != 1 || session.total != Some(3))
                {
                    if self.entered.elapsed() > Duration::from_secs(2) {
                        anyhow::bail!(
                            "句内定位未到达：position={} pending={} session={:?} repeat={:?} status={}",
                            state.position,
                            app.video.pending_start.is_some(),
                            app.media.session.video_sentence(),
                            app.video.sentence_repeat,
                            app.status
                        );
                    }
                    return Ok(false);
                }
                app.media.player.set("pause", "yes");
                app.save_video_progress();
                app.handle(Action::Page("settings".into()), window, cx);
                self.advance();
            }
            113 => {
                app.handle(Action::Page("video".into()), window, cx);
                self.advance();
            }
            114 => {
                if !self.stable() || !Self::at(app, &path, 4.8) || app.video.pending_start.is_some()
                {
                    return Ok(false);
                }
                ensure!(
                    app.video.sentence_repeat == Some(3)
                        && app
                            .media
                            .session
                            .video_sentence()
                            .is_some_and(|session| session.index == 1 && session.total == Some(3)),
                    "句内续播没有恢复逐句重复范围或播放点：position={} repeat={:?} session={:?}",
                    app.media.player.snapshot().position,
                    app.video.sentence_repeat,
                    app.media.session.video_sentence()
                );
                self.record(app, "逐句重复在句内 4.8 秒暂停后恢复同一句与播放点")?;
                window.resize(size(px(900.), px(700.)));
                app.open_assistant(window, cx);
                self.advance();
            }
            115 => {
                if f32::from(window.viewport_size().width) > 902. || !self.stable() {
                    return Ok(false);
                }
                Self::draw(window, cx);
                ensure!(
                    app.assistant_open && app.assistant_page_mode && app.assistant_columns == 1,
                    "窄窗没有切换到单列助手视图：open={} page={} columns={}",
                    app.assistant_open,
                    app.assistant_page_mode,
                    app.assistant_columns
                );
                self.record(app, "窄窗实际挂载单列助手视图")?;
                app.handle(Action::Assistant, window, cx);
                window.resize(size(px(1600.), px(900.)));
                app.open_assistant(window, cx);
                self.advance();
            }
            116 => {
                if f32::from(window.viewport_size().width) < 1595. || !self.stable() {
                    return Ok(false);
                }
                Self::draw(window, cx);
                ensure!(
                    app.assistant_open
                        && !app.assistant_page_mode
                        && app.assistant_embedded
                        && app.assistant_columns == 2,
                    "宽窗没有实际挂载助手与学习区两列：open={} page={} embedded={} columns={}",
                    app.assistant_open,
                    app.assistant_page_mode,
                    app.assistant_embedded,
                    app.assistant_columns
                );
                self.record(app, "宽窗实际挂载学习区与助手两列")?;
                app.video.fullscreen = true;
                Self::draw(window, cx);
                self.advance();
            }
            117 => {
                if !self.stable() {
                    return Ok(false);
                }
                Self::draw(window, cx);
                ensure!(
                    app.video.fullscreen
                        && app.assistant_open
                        && app.assistant_embedded
                        && app.assistant_columns == 2,
                    "全屏宽窗没有并排学习区与助手：fullscreen={} open={} embedded={} columns={}",
                    app.video.fullscreen,
                    app.assistant_open,
                    app.assistant_embedded,
                    app.assistant_columns
                );
                self.record(app, "全屏宽窗实际并排学习区与助手")?;
                window.resize(size(px(900.), px(700.)));
                self.advance();
            }
            118 => {
                if f32::from(window.viewport_size().width) > 902. || !self.stable() {
                    return Ok(false);
                }
                Self::draw(window, cx);
                ensure!(
                    app.video.fullscreen
                        && app.assistant_open
                        && app.assistant_page_mode
                        && app.assistant_columns == 1,
                    "全屏窄窗没有切换到单列助手：fullscreen={} open={} page={} columns={}",
                    app.video.fullscreen,
                    app.assistant_open,
                    app.assistant_page_mode,
                    app.assistant_columns
                );
                self.record(app, "全屏窄窗实际挂载单列助手")?;
                app.inputs["question"].update(cx, |input, cx| input.focus(window, cx));
                Self::dispatch_keys(window, cx, &["escape"]);
                self.advance();
            }
            119 => {
                if !self.stable() {
                    return Ok(false);
                }
                ensure!(
                    app.video.fullscreen && !app.assistant_open,
                    "第一次 Esc 没有返回全屏播放器：fullscreen={} open={}",
                    app.video.fullscreen,
                    app.assistant_open
                );
                self.record(app, "全屏助手输入框第一次 Esc 返回播放器")?;
                Self::dispatch_keys(window, cx, &["escape"]);
                self.advance();
            }
            120 => {
                if !self.stable() {
                    return Ok(false);
                }
                ensure!(!app.video.fullscreen, "第二次 Esc 没有退出全屏");
                self.record(app, "全屏播放器第二次 Esc 退出全屏")?;
                app.assistant.enabled = false;
                app.assistant.legacy = false;
                app.handle(Action::Page("video".into()), window, cx);
                self.advance();
            }
            121 => {
                if !self.stable() || app.page != "video" {
                    return Ok(false);
                }
                let a = Self::series(
                    "Series A",
                    "https://www.bilibili.com/video/BV1xx411c7mD",
                    &path,
                    40,
                    "A-P",
                );
                let b = Self::series(
                    "Series B",
                    "https://www.bilibili.com/video/BV1xx411c7mE",
                    &series_b_video(&app.lib),
                    30,
                    "B-P",
                );
                let mut videos = video_library::Collection::load(&app.lib)?;
                videos.add(std::slice::from_ref(&series_b_video(&app.lib)), Some(&b))?;
                videos.save(&app.lib)?;
                app.video.collection = videos;
                app.video.series = Some(a);
                app.video.tab = 1;
                ensure!(app.open(path.clone()), "无法打开选集夹具 A");
                self.advance();
            }
            122 => {
                if !Self::parts_ready(app, window, cx) || !self.stable() {
                    return Ok(false);
                }
                let a = app.video.series.clone().context("选集 A 丢失")?;
                ensure!(
                    a.parts.len() == 40 && a.current == Some(0),
                    "选集 A 夹具错误：parts={} current={:?}",
                    a.parts.len(),
                    a.current
                );
                app.scroll_parts_to(12, 0.25);
                app.save_video_progress();
                let saved = Self::saved_parts_anchor(app, &a).context("A 选集锚点未保存")?;
                ensure!(
                    saved.index == 12 && (saved.offset - 0.25).abs() < 0.02,
                    "A 选集锚点保存错误：{saved:?}"
                );
                self.record(app, "A 选集手动滚到 P13 并保存 0.25 行偏移")?;
                ensure!(app.open(series_b_video(&app.lib)), "无法打开选集夹具 B");
                self.advance();
            }
            123 => {
                if !Self::parts_ready(app, window, cx) {
                    if self.entered.elapsed() > Duration::from_secs(2) {
                        anyhow::bail!(
                            "B 选集列表不可用：tab={} laid_out={} page={} fullscreen={} assistant={} series={:?} key={:?}",
                            app.video.tab,
                            app.video.parts_scroll.0.borrow().last_item_size.is_some(),
                            app.page,
                            app.video.fullscreen,
                            app.assistant_open,
                            app.video.series.as_ref().map(|s| s.base.as_str()),
                            app.video.parts_series_key
                        );
                    }
                    return Ok(false);
                }
                if !self.stable() {
                    return Ok(false);
                }
                let b = app.video.series.clone().context("选集 B 丢失")?;
                ensure!(
                    b.base.ends_with("BV1xx411c7mE")
                        && app.video.parts_series_key.as_deref()
                            == Some(video_progress::series_key(&b).as_str())
                        && app.parts_top() == Some((0, 0.)),
                    "切换到 B 选集后没有从顶部开始：key={:?} top={:?}",
                    app.video.parts_series_key,
                    app.parts_top()
                );
                app.scroll_parts_to(3, 0.5);
                app.save_video_progress();
                let saved = Self::saved_parts_anchor(app, &b).with_context(|| {
                    format!(
                        "B 选集锚点未保存：tab={} key={:?} laid_out={} top={:?} base={}",
                        app.video.tab,
                        app.video.parts_series_key,
                        app.video.parts_scroll.0.borrow().last_item_size.is_some(),
                        app.parts_top(),
                        b.base
                    )
                })?;
                ensure!(
                    saved.index == 3 && (saved.offset - 0.5).abs() < 0.02,
                    "B 选集锚点保存错误：{saved:?}"
                );
                self.record(app, "B 选集独立保存 P4 半行偏移")?;
                ensure!(app.open(path.clone()), "无法重新打开选集夹具 A");
                self.advance();
            }
            124 => {
                if !Self::parts_ready(app, window, cx) || !self.stable() {
                    return Ok(false);
                }
                let a = app.video.series.clone().context("重新打开 A 后选集丢失")?;
                let top = app.parts_top().context("A 选集未布局")?;
                ensure!(
                    top.0 == 12 && (top.1 - 0.25).abs() < 0.02,
                    "A 选集没有恢复手动锚点：{top:?}"
                );
                self.record(app, "重新打开 A 恢复 P13 半行偏移")?;
                // Simulate a process restart: parse only the persisted state and
                // drop the in-memory list layout before opening B again.
                app.video_progress = video_progress::Progress::load(&app.lib);
                app.video.parts_series_key = None;
                app.reset_parts_scroll();
                app.restore_parts_anchor(Some(&video_progress::series_key(&a)));
                ensure!(app.open(series_b_video(&app.lib)), "重启后无法打开 B");
                self.advance();
            }
            125 => {
                if !Self::parts_ready(app, window, cx) || !self.stable() {
                    return Ok(false);
                }
                let b = app.video.series.clone().context("重启后选集 B 丢失")?;
                let top = app.parts_top().context("重启后 B 选集未布局")?;
                ensure!(
                    top.0 == 3 && (top.1 - 0.5).abs() < 0.02,
                    "重启后 B 选集没有恢复：{top:?} key={:?}",
                    app.video.parts_series_key
                );
                self.record(app, "重启后独立恢复 B 的 P4 半行偏移")?;
                let a = Self::series(
                    "Series A",
                    "https://www.bilibili.com/video/BV1xx411c7mD",
                    &path,
                    40,
                    "A-P",
                );
                let key = video_progress::series_key(&a);
                let mut saved: Value =
                    serde_json::from_str(&app.lib.setting(video_progress::KEY)?)?;
                saved["parts"][&key] = json!({"index":999,"offset":0.5});
                app.lib
                    .set_setting(video_progress::KEY, &saved.to_string())?;
                app.video_progress = video_progress::Progress::load(&app.lib);
                app.video.parts_series_key = None;
                app.reset_parts_scroll();
                ensure!(app.open(path.clone()), "无效锚点后无法打开 A");
                let _ = b;
                self.advance();
            }
            126 => {
                if !Self::parts_ready(app, window, cx) || !self.stable() {
                    return Ok(false);
                }
                let a = app.video.series.clone().context("无效锚点后选集 A 丢失")?;
                let top = app.parts_top().context("无效锚点后选集未布局")?;
                ensure!(
                    a.parts.len() == 40 && top == (0, 0.),
                    "无效选集锚点没有回退到播放 P：parts={} top={top:?}",
                    a.parts.len()
                );
                self.record(app, "越界选集锚点回退到当前播放 P")?;
                let cues: Vec<Cue> = (0..200)
                    .map(|index| Cue {
                        track: None,
                        start: index as f64 * 3.,
                        end: index as f64 * 3. + 2.8,
                        text: format!(
                            "Revision cue {} {}",
                            index + 1,
                            "extra ".repeat(index % 7 + 1)
                        ),
                    })
                    .collect();
                let transcript_path = transcript_video(&app.lib);
                video_subtitles::save(&app.lib, &transcript_path, &cues, &process::cancel_token())?;
                let key = video_progress::item_key(&app.video.collection, &transcript_path);
                app.video_progress.record(
                    key,
                    video_progress::Item {
                        position: 300.5,
                        completed: false,
                        sentence_repeat: None,
                        repeat_mode: 0,
                        reading: video_progress::Reading {
                            tab: 0,
                            transcript_open: true,
                            follow: false,
                            cue_start: Some(300.),
                            active_start: Some(300.),
                            cue_offset: 0.,
                            transcript_item: None,
                            transcript_cue_start: None,
                            transcript_offset: 0.,
                            transcript_revision: "stale-revision".into(),
                        },
                        updated_ms: 0,
                    },
                )?;
                app.video_progress.save(&app.lib)?;
                app.media.player.set("pause", "yes");
                ensure!(
                    app.open_continue(transcript_path, false),
                    "字幕换版夹具无法打开"
                );
                self.advance();
            }
            127 => {
                if !self.stable() || app.video.pending_start.is_some() {
                    return Ok(false);
                }
                if app.video.transcript.paragraphs.len() != 200 {
                    if self.entered.elapsed() > Duration::from_secs(5) {
                        anyhow::bail!(
                            "字幕换版夹具没有载入 200 段：cues={} paragraphs={} tab={} open={}",
                            app.video.cues.len(),
                            app.video.transcript.paragraphs.len(),
                            app.video.tab,
                            app.video.transcript_open
                        );
                    }
                    Self::draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    app.video.tab == 0 && app.video.transcript_open,
                    "字幕换版夹具没有打开全文：tab={} open={}",
                    app.video.tab,
                    app.video.transcript_open
                );
                Self::draw(window, cx);
                self.advance();
            }
            128 => {
                if !self.stable() {
                    return Ok(false);
                }
                let top = app.video.transcript_scroll.logical_scroll_top();
                ensure!(
                    top.item_ix == 100 && f32::from(top.offset_in_item).abs() < 0.5,
                    "字幕换版没有把播放句段落放到顶部：{:?}",
                    top
                );
                self.record(app, "字幕换版后按播放句段落恢复全文")?;
                app.save_video_progress();
                let key =
                    video_progress::item_key(&app.video.collection, &transcript_video(&app.lib));
                let saved = video_progress::Progress::load(&app.lib)
                    .get(&key)
                    .cloned()
                    .context("全文段落位置未保存")?;
                ensure!(
                    saved.reading.transcript_item == Some(100),
                    "全文段落位置保存错误：{:?}",
                    saved.reading
                );
                self.record(app, "全文顶部第 101 段被写入阅读快照")?;
                let mut reading = saved.reading.clone();
                reading.transcript_item = Some(150);
                app.video.reading_restore = Some(reading);
                app.video.set_cues(vec![]);
                let cues: Vec<Cue> = (0..200)
                    .map(|index| Cue {
                        track: None,
                        start: index as f64 * 3.,
                        end: index as f64 * 3. + 2.8,
                        text: format!(
                            "Revision cue {} {}",
                            index + 1,
                            "extra ".repeat(index % 7 + 1)
                        ),
                    })
                    .collect();
                app.video.set_cues(cues);
                Self::draw(window, cx);
                self.advance();
            }
            129 => {
                if !self.stable() {
                    return Ok(false);
                }
                let top = app.video.transcript_scroll.logical_scroll_top();
                ensure!(top.item_ix == 150, "全文段落位置没有精确恢复：{:?}", top);
                self.record(app, "同修订重开恢复第 151 段")?;
                // Translation-only changes keep the same English paragraphs and
                // timeline; the manual paragraph must win over the playback cue.
                app.video.active = Some(100);
                let translated = (0..200)
                    .map(|index| Cue {
                        track: None,
                        start: index as f64 * 3.,
                        end: index as f64 * 3. + 2.8,
                        text: format!(
                            "Revision cue {} {}\n中文译文 {}",
                            index + 1,
                            "extra ".repeat(index % 7 + 1),
                            index + 1
                        ),
                    })
                    .collect::<Vec<_>>();
                app.video.set_cues(translated);
                Self::draw(window, cx);
                self.advance();
            }
            130 => {
                if !self.stable() {
                    return Ok(false);
                }
                let top = app.video.transcript_scroll.logical_scroll_top();
                ensure!(
                    top.item_ix == 150,
                    "翻译完成回调没有保留手动阅读段落：{:?}",
                    top
                );
                self.record(app, "阅读中完成翻译后保留第 151 段手动位置")?;
                let first = app
                    .video
                    .transcript_scroll
                    .bounds_for_item(150)
                    .context("第 151 段没有行边界")?;
                let second = app
                    .video
                    .transcript_scroll
                    .bounds_for_item(151)
                    .context("第 152 段没有行边界")?;
                let start = point(first.left() + px(20.), first.top() + first.size.height / 2.);
                let end = point(
                    second.left() + px(140.),
                    second.top() + second.size.height / 2.,
                );
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(start),
                        native_probe_input::MouseEvent::Drag(end),
                        native_probe_input::MouseEvent::Up(end),
                    ],
                )?;
                self.advance();
            }
            131 => {
                if !self.stable() {
                    return Ok(false);
                }
                let selection = app
                    .video
                    .transcript_selection
                    .context("跨段拖选没有产生选区")?;
                ensure!(
                    selection.anchor.0 == 150 && selection.focus.0 == 151,
                    "跨段拖选没有覆盖第 151-152 段：{selection:?}"
                );
                let selected = app
                    .transcript_selection_text()
                    .context("跨段选区没有文本")?;
                let full = format!(
                    "{}\n\n{}",
                    app.video.transcript.paragraphs[150], app.video.transcript.paragraphs[151]
                );
                let (before, after) = selected
                    .split_once("\n\n")
                    .context("跨段选区缺少段落换行")?;
                ensure!(
                    selected.len() < full.len()
                        && selected != full
                        && app.video.transcript.paragraphs[150].ends_with(before)
                        && app.video.transcript.paragraphs[151].starts_with(after),
                    "跨段选区没有精确截取首尾段：{selected:?}"
                );
                app.handle(Action::VideoCopyTranscript, window, cx);
                let copied = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .unwrap_or_default();
                ensure!(copied == selected, "跨段复制内容不一致：{copied:?}");
                cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into()));
                Self::dispatch_keys(window, cx, &["cmd-c"]);
                self.advance();
            }
            132 => {
                if !self.stable() {
                    return Ok(false);
                }
                let selected = app
                    .transcript_selection_text()
                    .context("跨段选区没有文本")?;
                let shortcut = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .unwrap_or_default();
                ensure!(
                    shortcut == selected,
                    "Cmd+C 没有复制跨段选区：{shortcut:?} focused={}",
                    app.video.transcript_focus.is_focused(window)
                );
                self.record(app, "跨段拖选复制和 Cmd+C 保留段落换行")?;
                self.frozen_transcript = Some(app.video.transcript.text.clone());
                Self::dispatch_keys(
                    window,
                    cx,
                    &[if cfg!(target_os = "macos") {
                        "cmd-shift-l"
                    } else {
                        "ctrl-shift-l"
                    }],
                );
                self.advance();
            }
            133 => {
                if !self.stable() {
                    return Ok(false);
                }
                let (reference, _) = app
                    .assistant
                    .offer
                    .clone()
                    .context("浮层没有生成选文引用")?;
                let frozen = self.frozen_transcript.clone().context("没有冻结全文")?;
                ensure!(
                    app.assistant.offer_transcript.as_deref() == Some(frozen.as_str()),
                    "浮层没有冻结选文时的全文"
                );
                let changed = (0..200)
                    .map(|index| Cue {
                        track: None,
                        start: index as f64 * 3.,
                        end: index as f64 * 3. + 2.8,
                        text: format!("Changed transcript line {}", index + 1),
                    })
                    .collect::<Vec<_>>();
                app.video.set_cues(changed);
                app.assistant.references.clear();
                app.handle(Action::AssistantQuote(reference.clone()), window, cx);
                ensure!(
                    app.assistant
                        .references
                        .first()
                        .is_some_and(|item| item.text == reference.text)
                        && app.assistant.references.iter().any(|item| {
                            item.kind
                                == clarora_gpui::assistant::ReferenceKind::TranscriptBackground
                                && item.text == frozen
                                && item.source == reference.source
                                && item.revision == reference.revision
                        }),
                    "字幕换版后浮层没有沿用冻结全文：{:?}",
                    app.assistant.references
                );
                let payload =
                    clarora_gpui::assistant::messages("question", &app.assistant.references, &[])?;
                let content = payload
                    .last()
                    .and_then(|message| message["content"].as_str())
                    .unwrap_or_default();
                let title = app
                    .video
                    .collection
                    .active()
                    .map(|video| video.title.clone())
                    .unwrap_or_default();
                let path = app
                    .video
                    .path
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_default();
                ensure!(
                    !content.contains(&path) && !content.contains(&title),
                    "发送载荷包含视频路径或标题"
                );
                self.record(app, "字幕换版后浮层沿用冻结的同一修订全文")?;
                app.assistant.references.clear();
                app.assistant.offer = None;
                app.assistant.offer_transcript = None;
                app.set("question", "", window, cx);
                if app.assistant_open {
                    app.handle(Action::Assistant, window, cx);
                }
                Self::draw(window, cx);
                self.advance();
            }
            134 => {
                if !self.stable() {
                    return Ok(false);
                }
                let Some(first) = app.video.transcript_scroll.bounds_for_item(150) else {
                    Self::draw(window, cx);
                    return Ok(false);
                };
                let Some(second) = app.video.transcript_scroll.bounds_for_item(151) else {
                    Self::draw(window, cx);
                    return Ok(false);
                };
                let start = point(
                    second.left() + px(40.),
                    second.top() + second.size.height / 2.,
                );
                let end = point(
                    first.left() + first.size.width * 0.2,
                    first.top() + first.size.height / 2.,
                );
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(start),
                        native_probe_input::MouseEvent::Drag(end),
                        native_probe_input::MouseEvent::Up(end),
                    ],
                )?;
                self.advance();
            }
            135 => {
                if !self.stable() {
                    return Ok(false);
                }
                let selected = app
                    .transcript_selection_text()
                    .context("反向拖选没有文本")?;
                let (before, after) = selected.split_once("\n\n").with_context(|| {
                    format!(
                        "反向拖选缺少段落换行：selection={:?} text={selected:?}",
                        app.video.transcript_selection
                    )
                })?;
                ensure!(
                    app.video.transcript.paragraphs[150].ends_with(before)
                        && app.video.transcript.paragraphs[151].starts_with(after),
                    "反向拖选没有精确截取首尾段：{selected:?}"
                );
                self.record(app, "反向跨段拖选得到同一段文字")?;
                app.assistant.offer = None;
                app.assistant.offer_transcript = None;
                cx.notify();
                Self::draw(window, cx);
                self.advance();
            }
            136 => {
                if !self.stable() {
                    return Ok(false);
                }
                let Some(first) = app.video.transcript_scroll.bounds_for_item(150) else {
                    Self::draw(window, cx);
                    return Ok(false);
                };
                let Some(second) = app.video.transcript_scroll.bounds_for_item(151) else {
                    Self::draw(window, cx);
                    return Ok(false);
                };
                let start = point(
                    first.left() + px(100.),
                    first.top() + first.size.height / 2.,
                );
                let cross = point(
                    second.left() + px(100.),
                    second.top() + second.size.height / 2.,
                );
                let back = point(
                    first.right() - px(80.),
                    first.top() + first.size.height / 2.,
                );
                native_probe_input::send(
                    window,
                    cx,
                    vec![
                        native_probe_input::MouseEvent::Down(start),
                        native_probe_input::MouseEvent::Drag(cross),
                        native_probe_input::MouseEvent::Drag(back),
                        native_probe_input::MouseEvent::Up(back),
                    ],
                )?;
                self.advance();
            }
            137 => {
                if !self.stable() {
                    return Ok(false);
                }
                let selection = app
                    .video
                    .transcript_selection
                    .context("缩回起始段后没有选区")?;
                let selected = app
                    .transcript_selection_text()
                    .context("缩回起始段后没有文本")?;
                ensure!(
                    selection.anchor.0 == 150
                        && selection.focus.0 == 150
                        && !selected.contains("\n\n")
                        && app.video.transcript.paragraphs[150].contains(&selected),
                    "拖回起始段后选区没有缩回本段：{selection:?} {selected:?}"
                );
                self.record(app, "跨段后拖回起始段选区收缩到本段")?;
                app.video.transcript_selection = None;
                self.reanchor_text = Some(app.video.transcript.paragraphs[150].clone());
                let reading = video_progress::Reading {
                    tab: 0,
                    transcript_open: true,
                    follow: false,
                    transcript_item: Some(150),
                    transcript_cue_start: Some(451.),
                    transcript_revision: app.video.transcript.revision(),
                    ..Default::default()
                };
                let mut inserted = Vec::with_capacity(201);
                inserted.push(Cue {
                    track: None,
                    start: 0.,
                    end: 0.8,
                    text: "Inserted English paragraph".into(),
                });
                for cue in &app.video.cues {
                    inserted.push(Cue {
                        track: None,
                        start: cue.start + 1.,
                        end: cue.end + 1.,
                        text: cue.text.clone(),
                    });
                }
                app.video.reading_restore = Some(reading);
                app.video.set_cues(inserted);
                Self::draw(window, cx);
                self.advance();
            }
            138 => {
                if !self.stable() {
                    return Ok(false);
                }
                let expected = self.reanchor_text.clone().context("缺少换版前段落")?;
                let top = app.video.transcript_scroll.logical_scroll_top();
                ensure!(
                    top.item_ix == 151 && app.video.transcript.paragraphs[151] == expected,
                    "前方插入段落后没有按 cue 时间回到原内容：{:?} {:?}",
                    top,
                    app.video.transcript.paragraphs.get(151)
                );
                self.record(app, "前方插入英文字幕段落后仍读原内容")?;
                let reading = video_progress::Reading {
                    tab: 0,
                    transcript_open: true,
                    follow: false,
                    transcript_item: Some(151),
                    transcript_cue_start: Some(451.),
                    transcript_revision: app.video.transcript.revision(),
                    ..Default::default()
                };
                let removed = app
                    .video
                    .cues
                    .iter()
                    .skip(1)
                    .enumerate()
                    .map(|(index, cue)| Cue {
                        track: None,
                        start: index as f64 * 3.,
                        end: index as f64 * 3. + 2.8,
                        text: cue.text.clone(),
                    })
                    .collect::<Vec<_>>();
                app.video.reading_restore = Some(reading);
                app.video.set_cues(removed);
                Self::draw(window, cx);
                self.advance();
            }
            139 => {
                if !self.stable() {
                    return Ok(false);
                }
                let expected = self.reanchor_text.clone().context("缺少换版前段落")?;
                let top = app.video.transcript_scroll.logical_scroll_top();
                ensure!(
                    top.item_ix == 150 && app.video.transcript.paragraphs[150] == expected,
                    "删除前方段落后没有按 cue 时间回到原内容：{:?} {:?}",
                    top,
                    app.video.transcript.paragraphs.get(150)
                );
                self.record(app, "删除前方英文字幕段落后仍读原内容")?;
                let reading = video_progress::Reading {
                    tab: 0,
                    transcript_open: true,
                    follow: false,
                    transcript_item: Some(0),
                    transcript_cue_start: Some(9.9),
                    transcript_revision: app.video.transcript.revision(),
                    ..Default::default()
                };
                app.video.reading_restore = Some(reading);
                app.video.set_cues(vec![
                    Cue {
                        track: None,
                        start: 0.,
                        end: 10.,
                        text: "Merged paragraph".into(),
                    },
                    Cue {
                        track: None,
                        start: 10.1,
                        end: 12.,
                        text: "Next paragraph".into(),
                    },
                ]);
                Self::draw(window, cx);
                self.advance();
            }
            140 => {
                if !self.stable() {
                    return Ok(false);
                }
                let top = app.video.transcript_scroll.logical_scroll_top();
                ensure!(
                    top.item_ix == 0 && app.video.transcript.paragraphs[0] == "Merged paragraph",
                    "合并字幕没有按覆盖时间回到首段：{:?} {:?}",
                    top,
                    app.video.transcript.paragraphs
                );
                self.record(app, "合并字幕时锚点 9.9 秒仍落到覆盖段")?;
                let reading = video_progress::Reading {
                    tab: 0,
                    transcript_open: true,
                    follow: false,
                    transcript_item: Some(0),
                    transcript_cue_start: Some(9.9),
                    transcript_revision: app.video.transcript.revision(),
                    ..Default::default()
                };
                app.video.reading_restore = Some(reading);
                let mut overlapping = vec![
                    Cue {
                        track: None,
                        start: 9.0,
                        end: 10.0,
                        text: "Overlapping previous".into(),
                    },
                    Cue {
                        track: None,
                        start: 9.9,
                        end: 11.0,
                        text: "Exact start target".into(),
                    },
                ];
                for index in 0..20 {
                    overlapping.push(Cue {
                        track: None,
                        start: 11.5 + index as f64 * 0.5,
                        end: 11.9 + index as f64 * 0.5,
                        text: format!("Overlap filler {index}"),
                    });
                }
                app.video.set_cues(overlapping);
                Self::draw(window, cx);
                self.advance();
            }
            141 => {
                if !self.stable() {
                    return Ok(false);
                }
                let top = app.video.transcript_scroll.logical_scroll_top();
                ensure!(
                    top.item_ix == 1 && app.video.transcript.paragraphs[1] == "Exact start target",
                    "重叠字幕没有优先匹配精确起点：{:?} {:?}",
                    top,
                    app.video.transcript.paragraphs
                );
                self.record(app, "重叠字幕优先匹配精确起点而非覆盖段")?;
                app.video.transcript_selection = Some(crate::app_state::TranscriptSelection {
                    anchor: (0, 0),
                    focus: (0, 5),
                });
                let old_press = point(px(400.), px(400.));
                app.subtitle_text.borrow_mut().set_probe_selection(
                    subtitle_text_ui::Surface::Video,
                    "Old subtitle sentence",
                    0,
                    16,
                    old_press,
                );
                app.assistant.last_press = Some(old_press);
                app.assistant.last_source = crate::assistant_ui::SelectionSource::Transcript;
                app.assistant.press = None;
                app.assistant.offer = None;
                app.assistant.offer_transcript = None;
                app.set("question", "Input quote fixture", window, cx);
                app.open_assistant(window, cx);
                app.inputs["question"].update(cx, |state, cx| state.focus(window, cx));
                Self::dispatch_keys(
                    window,
                    cx,
                    &[
                        if cfg!(target_os = "macos") {
                            "cmd-a"
                        } else {
                            "ctrl-a"
                        },
                        if cfg!(target_os = "macos") {
                            "cmd-shift-l"
                        } else {
                            "ctrl-shift-l"
                        },
                    ],
                );
                self.advance();
            }
            142 => {
                if !self.stable() {
                    return Ok(false);
                }
                let (reference, _) = app
                    .assistant
                    .offer
                    .clone()
                    .context("输入框选区没有生成引用浮层")?;
                ensure!(
                    reference.kind == clarora_gpui::assistant::ReferenceKind::Plain
                        && reference.text == "Input quote fixture"
                        && app.assistant.offer_transcript.is_none(),
                    "键盘焦点在助手输入框时没有引用当前输入选区：{:?} {:?}",
                    reference,
                    app.assistant.offer_transcript
                );
                app.assistant.references.clear();
                app.handle(Action::AssistantQuote(reference.clone()), window, cx);
                ensure!(
                    app.assistant.references.len() == 1 && app.assistant.references[0] == reference,
                    "输入框选区引用后没有生成对应普通引用：{:?}",
                    app.assistant.references
                );
                self.record(app, "键盘焦点在助手输入框时引用当前输入文字")?;
                app.assistant.offer = None;
                app.assistant.offer_transcript = None;
                app.assistant.references.clear();
                app.video.transcript_selection = None;
                app.assistant.enabled = false;
                app.assistant.legacy = false;
                app.handle(Action::Page("video".into()), window, cx);
                let fresh = fresh_download_video(&app.lib);
                std::fs::copy(video(&app.lib), &fresh)?;
                app.video.sentence_repeat = Some(3);
                ensure!(
                    app.open_downloaded_video(fresh, &app.video.group.clone()),
                    "无字幕下载夹具无法打开：{}",
                    app.status
                );
                self.advance();
            }
            143 => {
                let state = app.media.player.snapshot();
                let fresh = fresh_download_video(&app.lib);
                if state.path != fresh.to_string_lossy() || state.duration <= 0. {
                    return Ok(false);
                }
                ensure!(
                    app.video.sentence_repeat.is_none()
                        && app.video.pending_start.is_none()
                        && app.media.session.video_sentence().is_none()
                        && !state.paused,
                    "下载的无字幕视频没有切回正常播放：repeat={:?}, pending={}, sentence={}, paused={}",
                    app.video.sentence_repeat,
                    app.video.pending_start.is_some(),
                    app.media.session.video_sentence().is_some(),
                    state.paused
                );
                self.record(app, "下载的无字幕视频在逐句模式下自动切换正常播放")?;
                self.report(Some(true), None)?;
                return Ok(true);
            }
            _ => return Ok(true),
        }
        Ok(false)
    }
    fn clicked_cue_playing(app: &AppView, path: &Path, index: usize, three: bool) -> bool {
        let state = app.media.player.snapshot();
        let Some(session) = app.media.session.video_sentence() else {
            return false;
        };
        state.path == path.to_string_lossy()
            && !state.paused
            && state.error.is_empty()
            && app.video.sentence_repeat.is_some() == three
            && session.total.is_some() == three
            && session.index == index
            && state.position >= session.range.0 - 0.05
            && state.position < session.range.0 + 1.
            && state.sentence_repeat.as_ref().is_some_and(|repeat| {
                repeat.request_id == session.request_id
                    && repeat.total_plays == if three { Some(3) } else { None }
                    && repeat.current_play == 1
                    && !repeat.finished
                    && (repeat.start - session.range.0).abs() < 0.001
                    && (repeat.end - session.range.1).abs() < 0.001
            })
    }
    fn paused_middle_repeat(app: &AppView, path: &std::path::Path) -> bool {
        Self::paused_repeat_at(app, path, 4.)
    }
    fn paused_repeat_at(app: &AppView, path: &std::path::Path, expected: f64) -> bool {
        let state = app.media.player.snapshot();
        state.path == path.to_string_lossy()
            && state.paused
            && (state.position - expected).abs() < 0.18
            && app.video.sentence_repeat.is_some()
            && app.media.session.mode == PlaybackMode::Normal
            && app.video.pending_start.is_none()
            && app
                .media
                .session
                .video_sentence()
                .is_some_and(|s| s.total.is_some() && s.index == 1 && padded_range(s, 4., 8.))
            && state.sentence_repeat.as_ref().is_some_and(|s| {
                padded_native(s, 4., 8.)
                    && s.total_plays == Some(3)
                    && s.current_play == 1
                    && app
                        .media
                        .session
                        .video_sentence()
                        .is_some_and(|session| session.request_id == s.request_id)
            })
    }
    fn key(key: &str, is_held: bool) -> KeyDownEvent {
        // Sentence navigation now lives on Shift+arrows; plain arrows seek by
        // two seconds. Existing sentence scenarios use this helper.
        let chord = if matches!(key, "left" | "right") {
            format!("shift-{key}")
        } else {
            key.to_owned()
        };
        KeyDownEvent {
            keystroke: Keystroke::parse(&chord).expect("probe key"),
            is_held,
        }
    }
    fn plain_key(key: &str, is_held: bool) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: Keystroke::parse(key).expect("probe key"),
            is_held,
        }
    }
    fn dispatch_keys(window: &Window, cx: &mut Context<AppView>, keys: &[&str]) {
        let handle = window.window_handle();
        let keys = keys
            .iter()
            .map(|key| {
                let chord = if matches!(*key, "left" | "right") {
                    format!("shift-{key}")
                } else {
                    (*key).to_owned()
                };
                Keystroke::parse(&chord).expect("probe key")
            })
            .collect::<Vec<_>>();
        cx.defer(move |cx| {
            let _ = handle.update(cx, move |_, window, cx| {
                window.draw(cx).clear();
                for key in keys {
                    window.dispatch_keystroke(key, cx);
                }
            });
        });
    }
    fn dispatch_plain_keys(window: &Window, cx: &mut Context<AppView>, keys: &[&str]) {
        let handle = window.window_handle();
        let keys = keys
            .iter()
            .map(|key| Keystroke::parse(key).expect("probe key"))
            .collect::<Vec<_>>();
        cx.defer(move |cx| {
            let _ = handle.update(cx, move |_, window, cx| {
                window.draw(cx).clear();
                for key in keys {
                    window.dispatch_keystroke(key, cx);
                }
            });
        });
    }
    fn draw(window: &Window, cx: &mut Context<AppView>) {
        let handle = window.window_handle();
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, cx| window.draw(cx).clear())
                .expect("draw fullscreen assistant diagnostic");
        });
    }
}

fn padded_range(session: clarora_gpui::video_repeat::Session, start: f64, cue_end: f64) -> bool {
    session.range.0 == start
        && session.range.1 >= cue_end
        && session.range.1 <= cue_end + clarora_gpui::video_repeat::END_PADDING + 0.001
}

fn padded_native(repeat: &clarora_gpui::media::SentenceRepeat, start: f64, cue_end: f64) -> bool {
    repeat.start == start
        && repeat.end >= cue_end
        && repeat.end <= cue_end + clarora_gpui::video_repeat::END_PADDING + 0.001
}
