//! Video domain commands, lifecycle hooks, and subtitle translation.
mod completed;
mod library_ops;
use crate::domains::*;
pub(in crate::domains) use completed::Completed;
pub(in crate::domains) enum Command {
    VideoTimelineSeek(f64),
    VideoFullscreen,
    VideoExitFullscreen,
    VideoPrecision,
    VideoSubtitleSize(u8),
    VideoRepeatTail(u16),
    VideoCaptions,
    VideoTranslate,
    VideoClearLoop,
    VideoRepeatCue,
    VideoSentenceRepeat(Option<usize>, Option<u32>),
    VideoRepeatLeadMode(clarora_gpui::video_repeat::RepeatLeadMode),
    VideoStopSentenceRepeat,
    VideoSentence(bool),
    VideoArrow(bool, bool),
    VideoCancelPart,
    VideoPlayCue(usize),
    VideoCopySubtitle(Option<usize>),
    VideoImport,
    VideoImportRetry,
    VideoImportEdit,
    DismissVideoImport,
    ReadParts,
    SelectPart(usize),
    SelectPartAtEnd(usize),
    AutoNextPart,
    VideoTranscribe,
    VideoTranscribeAll,
    VideoTranscribeStronger,
    VideoTranslateAll,
    CancelVideoSubtitles,
    DismissVideoSubtitles,
    VideoAsk(video_qa::Scope),
    VideoText(crate::app_state::VideoTextMode),
    VideoFollow,
    VideoSideBySide(bool),
    VideoPanel(usize),
    VideoTools,
    VideoTranscriptMode(bool),
    VideoCopyTranscript,
    VideoAskTranscript,
    VideoAnnotate(usize),
    VideoAnnotationEdit(String),
    VideoAnnotationSave,
    VideoAnnotationCancel,
    VideoAnnotationDelete(String),
    VideoSelect(String),
    VideoSelectFromStart(String),
    VideoRelink(String),
    VideoEpisodes(String),
    VideoSubtitleExport,
    VideoGroupFilter(String),
    VideoStar(String),
    VideoStarFilter,
    VideoGroupNew,
    VideoGroupRename,
    VideoGroupDelete,
    VideoSetGroup(String, String),
    VideoDiscoverCategory(clarora_gpui::video_discover::Category),
    VideoDiscoverSearch,
    VideoDiscoverClearSearch,
    VideoDiscoverOpenChannel(clarora_gpui::video_discover::VideoChannel),
    VideoDiscoverBackToChannels,
    VideoDiscoverPreview {
        watch_url: String,
        title: String,
        channel: String,
    },
    VideoDiscoverStopPreview,
    VideoDiscoverDownload {
        watch_url: String,
        channel: String,
    },
}
impl Command {
    pub(in crate::domains) fn effects(&self, app: &AppView) -> Effects {
        Effects {
            restore_focus: (app.page == "video"
                && matches!(
                    self,
                    Command::VideoTimelineSeek(..)
                        | Command::VideoPrecision
                        | Command::VideoSubtitleSize(..)
                        | Command::VideoRepeatTail(..)
                        | Command::VideoCaptions
                        | Command::VideoClearLoop
                        | Command::VideoRepeatCue
                        | Command::VideoSentenceRepeat(..)
                        | Command::VideoRepeatLeadMode(..)
                        | Command::VideoStopSentenceRepeat
                        | Command::VideoSentence(..)
                        | Command::VideoPlayCue(..)
                )),
            leave_video_sentence: false,
            ..Effects::default()
        }
    }
    pub(in crate::domains) fn execute(
        self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        if app.video_preview_active()
            && matches!(
                &self,
                Command::VideoPlayCue(_)
                    | Command::VideoCopyTranscript
                    | Command::VideoAskTranscript
                    | Command::VideoAnnotate(_)
                    | Command::VideoAnnotationSave
            )
        {
            anyhow::bail!("请先下载视频再使用本地字幕操作");
        }
        if matches!(
            &self,
            Command::VideoSelect(_)
                | Command::VideoSelectFromStart(_)
                | Command::VideoEpisodes(_)
                | Command::SelectPart(_)
        ) && (app.video_preview_active() || app.video.discover.preview_loading_url.is_some())
        {
            app.stop_video_discover_preview();
        }
        match self {
            Command::VideoTimelineSeek(time) => {
                if app.page == "video"
                    && !app.video_preview_active()
                    && app.video.sentence_repeat.is_some()
                {
                    app.seek_video_timeline_repeat(time)?;
                } else {
                    app.handle(Action::SeekTo(time), window, cx);
                }
            }

            Command::VideoFullscreen => {
                ensure!(
                    app.page == "video" && app.media.session.path.is_some(),
                    "请先打开视频"
                );
                if app.video.fullscreen {
                    app.leave_video_fullscreen(window, cx);
                } else {
                    app.video.fullscreen_owned = !window.is_fullscreen();
                    app.video.fullscreen_seen = window.is_fullscreen();
                    app.video.fullscreen = true;
                    window.focus(&app.focus, cx);
                    if app.video.fullscreen_owned {
                        window.toggle_fullscreen();
                    }
                }
            }

            Command::VideoExitFullscreen => app.leave_video_fullscreen(window, cx),

            Command::VideoCaptions => {
                ensure!(app.page == "video", "请先进入视频学习");
                let enabled = !app.video_overlay_enabled();
                app.lib.set_setting(
                    "video_captions_enabled",
                    if enabled { "true" } else { "false" },
                )?;
                app.video.captions_enabled = enabled;
                app.video.captions_explicit = true;
                if enabled && app.video.caption_source == VideoCaptionSource::Hidden {
                    app.video.caption_source = if app.video.cues.is_empty() {
                        VideoCaptionSource::Track
                    } else {
                        VideoCaptionSource::Transcript
                    };
                    app.media.player.set("sid", "auto");
                }
                app.media.player.set_subtitles_visible(
                    enabled && app.video.text_mode == crate::app_state::VideoTextMode::Bilingual,
                );
                app.report_status(
                    FeedbackKind::Info,
                    if enabled {
                        "画面字幕已开启"
                    } else {
                        "画面字幕已关闭，字幕列表仍保留"
                    }
                    .into(),
                );
            }

            Command::VideoTranslate => {
                ensure!(app.tasks.video_job.is_none(), "请先完成后台字幕生成再翻译");
                ensure!(app.page == "video", "请先进入视频学习");
                ensure!(!app.tasks.foreground.is_running(), "请等待当前任务完成");
                video_subtitles::english_source(&app.video.cues)?;
                let target = clarora_gpui::language::TargetLang::from_library(&app.lib);
                if subtitles::has_translation(&app.video.cues, target) {
                    let ui = app.ui_lang;
                    let (title, message) = ui.retranslate(target);
                    let view = cx.entity().downgrade();
                    window.open_alert_dialog(cx, move |dialog, window, _cx| {
                        let view = view.clone();
                        dialog
                            .title(title.clone())
                            .confirm()
                            .w((window.viewport_size().width - px(32.)).min(px(480.)))
                            .button_props(
                                DialogButtonProps::default()
                                    .cancel_text(ui.text("取消", "Cancelar"))
                                    .ok_text(ui.text("重新翻译", "Volver a traducir")),
                            )
                            .child(div().text_sm().child(message))
                            .on_ok(move |_, _window, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    if let Err(error) = this.begin_video_translate() {
                                        this.report_status(
                                            FeedbackKind::Error,
                                            format!(
                                                "{}{error:#}",
                                                this.ui_lang.text(
                                                    "重新翻译失败：",
                                                    "No se pudo repetir la traducción: "
                                                )
                                            ),
                                        );
                                    }
                                    cx.notify();
                                });
                                true
                            })
                    });
                    return Ok(());
                }
                app.begin_video_translate()?;
            }

            Command::VideoSubtitleSize(size) => {
                ensure!([14, 16, 20, 24, 28, 32].contains(&size), "无效字幕字号");
                app.lib
                    .set_setting("video_subtitle_size", &size.to_string())?;
                app.video.subtitle_size = size;
            }

            Command::VideoRepeatTail(ms) => {
                ensure!(
                    [200, 350, 500, 650].contains(&ms),
                    "逐句尾音需要 0.2–0.65 秒"
                );
                app.lib
                    .set_setting("video_repeat_tail_ms", &ms.to_string())?;
                app.video.repeat_tail_ms = ms;
                if app.media.session.video_sentence().is_some() {
                    app.report_status(
                        FeedbackKind::Info,
                        "逐句尾音已保存；重新开启逐句循环后生效".into(),
                    );
                }
            }

            Command::VideoPrecision => {
                app.video.precision = !app.video.precision;
                if app.video.precision && app.media.session.is_video() {
                    app.remember_video_repeat_before_clip();
                    let has_range = app
                        .media
                        .session
                        .loop_a
                        .zip(app.media.session.loop_b)
                        .is_some_and(|(a, b)| b > a);
                    if !has_range {
                        let position = app.media.snapshot.position;
                        let duration = app.media.snapshot.duration;
                        let index =
                            video_subtitles::active(&app.video.cues, position).or_else(|| {
                                clarora_gpui::video_repeat::at_or_next(
                                    &app.video.cues,
                                    position,
                                    duration,
                                )
                            });
                        if let Some(cue) = index.and_then(|i| app.video.cues.get(i)).cloned() {
                            let end = cue.end.min(duration);
                            if duration > 0. && end > cue.start {
                                let paused = app.media.snapshot.paused;
                                app.media.session.loop_a = Some(cue.start);
                                app.media.session.loop_b = Some(end);
                                app.media.session.mode = PlaybackMode::Ab;
                                app.media.player.command([
                                    "seek".into(),
                                    cue.start.to_string(),
                                    "absolute+exact".into(),
                                ]);
                                if paused {
                                    app.media.player.set("pause", "yes");
                                }
                                app.report_status(
                                    FeedbackKind::Info,
                                    "已按当前句设置 A–B，可拖动进度条边界调整".into(),
                                );
                            }
                        }
                    }
                } else if !app.video.precision && app.media.session.is_video() {
                    app.media.session.loop_a = None;
                    app.media.session.loop_b = None;
                    app.restore_video_repeat_after_clip(None);
                }
            }

            Command::VideoClearLoop => {
                app.media.session.loop_a = None;
                app.media.session.loop_b = None;
                app.restore_video_repeat_after_clip(None);
            }

            Command::VideoRepeatCue => {
                app.start_video_sentence_repeat(None, None)?;
            }

            Command::VideoSentenceRepeat(index, total) => {
                app.start_video_sentence_repeat(index, total)?;
            }

            Command::VideoRepeatLeadMode(mode) => {
                app.set_video_repeat_lead_mode(mode)?;
            }

            Command::VideoStopSentenceRepeat => app.clear_video_sentence_repeat(),

            Command::VideoArrow(next, held) => app.video_arrow(next, held, window, cx),

            Command::VideoCancelPart => {}

            Command::VideoPlayCue(index) => {
                ensure!(
                    app.page == "video" && app.media.session.path.is_some(),
                    "请先打开视频"
                );
                let cue = app.video.cues.get(index).context("字幕行不存在")?;
                let start = cue.start;
                ensure!(start.is_finite() && start >= 0., "字幕时间无效");
                if app.video.sentence_repeat.is_some()
                    || app.media.session.video_sentence().is_some()
                {
                    // A subtitle click chooses a new sentence in the current
                    // repeat mode, restarting its play count from the beginning.
                    app.start_video_sentence_repeat(Some(index), app.video.sentence_repeat)?;
                    return Ok(());
                }
                app.reset_video_sentence_request();
                // A previous sentence loop must not pull playback back to its B point.
                if app.media.session.mode == PlaybackMode::Ab {
                    app.media.session.mode = PlaybackMode::Normal;
                }
                app.media.player.command([
                    "seek".into(),
                    start.to_string(),
                    "absolute+exact".into(),
                ]);
                app.media.player.set("pause", "no");
            }

            Command::VideoSentence(next) => {
                if app.video.pending_start.is_some() {
                    app.poll_pending_video_start();
                    if app.video.pending_start.is_some() {
                        app.report_status(
                            FeedbackKind::Info,
                            "逐句重复模式正在等待当前视频和字幕就绪".into(),
                        );
                        return Ok(());
                    }
                }
                if let Some(mut session) = app
                    .media
                    .session
                    .video_sentence()
                    .filter(|s| s.total.is_some())
                {
                    let path = app.video.path.as_ref().context("请先打开视频")?;
                    ensure!(
                        app.media.session.path.as_ref() == Some(path),
                        "视频正在切换"
                    );
                    if session.step(
                        &app.media.player,
                        path,
                        &app.video.cues,
                        next,
                        app.media.snapshot.duration,
                    )? {
                        app.media.session.set_video_sentence(Some(session));
                        app.follow_video_repeat(false);
                    } else {
                        app.report_status(
                            FeedbackKind::Info,
                            if next {
                                "已经是最后一句"
                            } else {
                                "已经是第一句"
                            }
                            .into(),
                        );
                    }
                    return Ok(());
                }
                let path = app.video.path.as_ref().context("请先打开视频")?;
                ensure!(
                    app.page == "video"
                        && app.media.session.path.as_ref() == Some(path)
                        && app.media.snapshot.path == path.to_string_lossy(),
                    "视频正在切换，请稍候再切句"
                );
                let Some(index) = clarora_gpui::video_repeat::adjacent(
                    &app.video.cues,
                    app.media.snapshot.position,
                    next,
                    app.media.snapshot.duration,
                ) else {
                    app.report_status(
                        FeedbackKind::Info,
                        if app.video.cues.is_empty() {
                            "暂无字幕，请先生成或导入字幕"
                        } else if next {
                            "已经是最后一句"
                        } else {
                            "已经是第一句"
                        }
                        .into(),
                    );
                    return Ok(());
                };
                let target = app.video.cues[index].start;
                app.clear_video_sentence_repeat();
                // Moving to another sentence exits the previous A/B loop.
                if app.media.session.mode == PlaybackMode::Ab {
                    app.media.session.mode = PlaybackMode::Normal;
                }
                app.media.player.command([
                    "seek".into(),
                    target.to_string(),
                    "absolute+exact".into(),
                ]);
            }

            Command::VideoImport => app.open_video_import_dialog(window, cx)?,

            Command::VideoImportRetry => {
                let draft = app
                    .video
                    .import_recovery
                    .clone()
                    .context("导入参数已失效，请重新打开导入弹框")?;
                if app.page != "video" {
                    app.handle(Action::Page("video".into()), window, cx);
                }
                ensure!(app.page == "video", "请先进入视频学习");
                app.clear_feedback_error();
                app.begin_video_link_import(&draft.raw, false, draft.group, draft.part)?;
                app.video.import_recovery = None;
            }

            Command::VideoImportEdit => {
                let draft = app
                    .video
                    .import_recovery
                    .clone()
                    .context("导入参数已失效，请重新打开导入弹框")?;
                if app.page != "video" {
                    app.handle(Action::Page("video".into()), window, cx);
                }
                ensure!(app.page == "video", "请先进入视频学习");
                app.clear_feedback_error();
                app.video.import_edit = Some(draft);
                app.open_video_import_dialog(window, cx)?;
            }

            Command::DismissVideoImport => {
                app.video.import_recovery = None;
            }

            Command::ReadParts => {
                if let Some(link) = app.video.series.as_ref().map(|series| series.base.clone()) {
                    app.begin_video_link_import(&link, true, app.video.group.clone(), None)?;
                } else {
                    app.open_video_import_dialog(window, cx)?;
                }
            }

            Command::SelectPart(index) => app.start_part(index),

            Command::SelectPartAtEnd(index) => app.start_part_from(index, true),

            Command::AutoNextPart => {
                let enabled = !app.video.auto_next_part;
                app.lib
                    .set_setting("video_auto_next", if enabled { "true" } else { "false" })?;
                app.video.auto_next_part = enabled;
                app.media.session.end_handled = false;
                // `poll` stops once the final sentence completed, so toggling
                // the switch after that pause would otherwise wait for EOF that
                // never comes. The next Play would then clear the finished
                // sentence and silently drop "three plays per sentence".
                if clarora_gpui::video_repeat::auto_next_continues_finished_sentence(
                    enabled,
                    app.page == "video",
                    app.media
                        .session
                        .video_sentence()
                        .is_some_and(|session| session.is_completed()),
                ) {
                    let snapshot = app.media.player.snapshot();
                    app.complete_video_once();
                    if app.can_auto_advance_video(&snapshot) {
                        app.advance_video_auto();
                    }
                }
            }

            Command::VideoAsk(scope) => {
                ensure!(app.page == "video", "请先进入视频学习");
                ensure!(!app.chat.running, "请等待当前回答完成或取消后切换引用");
                app.prepare_video_material(scope)?;
                if scope != video_qa::Scope::All {
                    app.media.player.set("pause", "yes");
                }
                let material = app.video.material.as_ref().context("请先选取字幕")?;
                let text = clarora_gpui::assistant::plain_reference(&material.text);
                if scope == video_qa::Scope::All {
                    app.add_material_background(text, window, cx)?;
                } else {
                    app.add_subtitle_question(text, None, true, window, cx)?;
                }
            }

            Command::VideoStar(key) => {
                let starred = clarora_gpui::video_stars::toggle(&app.lib, &key)?;
                if starred {
                    app.video.starred_keys.insert(key);
                } else {
                    app.video.starred_keys.remove(&key);
                }
                app.refresh();
                app.report_status(
                    FeedbackKind::Info,
                    if starred {
                        "已加入重点复习星标".into()
                    } else {
                        "已取消重点复习星标".into()
                    },
                );
            }

            Command::VideoStarFilter => {
                app.video.star_only = !app.video.star_only;
                app.refresh();
            }

            Command::VideoGroupFilter(group) => {
                ensure!(
                    group.is_empty()
                        || group == video_library::UNGROUPED
                        || app.video.collection.has_group(&group),
                    "视频分组不存在"
                );
                app.video.group = group;
                app.lib
                    .set_setting("video_group_filter", &app.video.group)?;
            }

            Command::VideoGroupNew => {
                ensure!(!app.tasks.foreground.is_running(), "请等待当前任务完成");
                app.open_video_group_dialog(None, window, cx);
            }

            Command::VideoGroupRename => {
                ensure!(!app.tasks.foreground.is_running(), "请等待当前任务完成");
                let group = app.video.group.clone();
                ensure!(
                    !group.is_empty() && group != video_library::UNGROUPED,
                    "请先选择一个视频分组"
                );
                app.open_video_group_dialog(Some(group), window, cx);
            }

            Command::VideoGroupDelete => {
                ensure!(!app.tasks.foreground.is_running(), "请等待当前任务完成");
                let group = app.video.group.clone();
                ensure!(
                    !group.is_empty() && group != video_library::UNGROUPED,
                    "请先选择一个视频分组"
                );
                app.confirm_video_group_delete(group, window, cx);
            }

            Command::VideoSetGroup(key, group) => {
                ensure!(!app.tasks.foreground.is_running(), "请等待当前任务完成");
                let label = if group.is_empty() || group == video_library::UNGROUPED {
                    "未分组".into()
                } else {
                    group.clone()
                };
                let mut videos = video_library::Collection::load(&app.lib)?;
                videos.set_group(&key, &group)?;
                videos.save(&app.lib)?;
                app.video.collection = videos;
                app.report_status(FeedbackKind::Info, format!("已移动到“{label}”"));
            }

            Command::VideoTranscribe => app.begin_background_subtitles(false)?,

            Command::VideoTranscribeAll => app.begin_background_subtitles(true)?,

            Command::VideoTranscribeStronger => {
                let (model, _) = app
                    .stronger_local_model()
                    .context("没有已下载的更高精度同语言本机转写模型；请先在设置 → 语音模型下载")?;
                app.begin_background_subtitles_stronger(model.id)?;
            }

            Command::VideoTranslateAll => app.begin_background_translation_all()?,

            Command::CancelVideoSubtitles => {
                if let Some(job) = &app.tasks.video_job {
                    job.cancel.store(true, Ordering::SeqCst);
                }
                if let Some(n) = app.tasks.video_notice.as_mut().filter(|n| n.active()) {
                    n.state = TaskState::Cancelling;
                    n.detail = "正在停止后台字幕队列，已完成的字幕会保留".into();
                }
            }

            Command::DismissVideoSubtitles => {
                if app.tasks.video_job.is_none() {
                    app.tasks.video_notice = None;
                }
            }

            Command::VideoTools => app.video.tools_open = !app.video.tools_open,

            Command::VideoSelect(key) => {
                let mode = (matches!(app.video.tab, 0 | 3) && app.page == "video")
                    .then_some(app.video.transcript_open);
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "请完成或取消当前任务后再切换视频"
                );
                if app.select_source_only(&key, true, false)? {
                    app.refresh_auto_background(cx)?;
                    return Ok(());
                }
                let mut videos = video_library::Collection::load(&app.lib)?;
                let video = videos.select(&key)?;
                videos.save(&app.lib)?;
                app.video.collection = videos;
                app.save_media_position();
                app.save_video_progress();
                let path = video.resume_path().context("视频文件不可用")?;
                if !app.open_continue(path, true) {
                    return Ok(());
                }
                if let Some(full) = mode {
                    app.video.tab = 0;
                    app.video.transcript_open = full;
                    if let Some(reading) = &mut app.video.reading_restore {
                        reading.tab = 0;
                        reading.transcript_open = full;
                    }
                }
                app.video.tools_open = false;
                app.refresh_auto_background(cx)?;
                app.report_status(FeedbackKind::Info, format!("已选择：{}", video.title));
            }

            Command::VideoSelectFromStart(key) => {
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "请完成或取消当前任务后再切换视频"
                );
                if app.select_source_only(&key, true, true)? {
                    app.refresh_auto_background(cx)?;
                    return Ok(());
                }
                let mut videos = video_library::Collection::load(&app.lib)?;
                let video = videos.select(&key)?;
                videos.save(&app.lib)?;
                app.video.collection = videos;
                app.save_media_position();
                app.save_video_progress();
                let path = video.resume_path().context("视频文件不可用")?;
                if !app.open_from_start(path, true) {
                    return Ok(());
                }
                app.video.tools_open = false;
                app.refresh_auto_background(cx)?;
                app.report_status(FeedbackKind::Info, format!("从头播放：{}", video.title));
            }

            Command::VideoRelink(key) => {
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "请完成或取消当前任务后再关联本地文件"
                );
                let videos = video_library::Collection::load(&app.lib)?;
                let video = videos
                    .items
                    .iter()
                    .find(|video| video.id == key)
                    .context("该视频已移出收藏")?;
                ensure!(video.origin.is_some(), "这个视频没有可关联的在线来源");
                app.video.relink = Some(key.clone());
                app.pick("video-relink", window, cx);
            }

            Command::VideoEpisodes(key) => {
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "请完成或取消当前任务后再切换视频"
                );
                if app.select_source_only(&key, false, false)? {
                    app.refresh_auto_background(cx)?;
                    return Ok(());
                }
                if app.video.collection.selected.as_ref() != Some(&key) || app.video.path.is_none()
                {
                    let mut videos = video_library::Collection::load(&app.lib)?;
                    let video = videos.select(&key)?;
                    videos.save(&app.lib)?;
                    app.save_media_position();
                    app.save_video_progress();
                    app.video.collection = videos;
                    let path = video.resume_path().context("视频文件不可用")?;
                    if !app.open_continue(path, false) {
                        return Ok(());
                    }
                    app.media.player.command(["set", "pause", "yes"]);
                    app.refresh_auto_background(cx)?;
                }
                app.video.section = app_state::VideoSection::Study;
                app.video.tab = 1;
                if let Some(reading) = &mut app.video.reading_restore {
                    reading.tab = 1;
                }
                app.video.tools_open = false;
            }

            Command::VideoSideBySide(side) => {
                app.lib
                    .set_setting("video_study_layout", if side { "side" } else { "stacked" })?;
                app.video.side_by_side = side;
                app.video.height_drag = None;
                app.video.resize = None;
                if app.video.follow
                    && let Some(i) = app.video.active
                {
                    app.video.center.request(i);
                }
            }
            Command::VideoPanel(tab) => {
                ensure!(tab <= 4, "无效学习面板");
                use crate::app_state::VideoSection;
                if tab == 1 {
                    let open = !app.directory_visible();
                    app.lib
                        .set_setting("video_directory_open", if open { "true" } else { "false" })?;
                    app.video.directory_open = open;
                    app.video.tab = 0;
                    if let Some(reading) = &mut app.video.reading_restore {
                        reading.tab = 0;
                    }
                } else if tab != 2 {
                    let section = match tab {
                        3 => VideoSection::Library,
                        4 => VideoSection::Discover,
                        _ => VideoSection::Study,
                    };
                    if app.video_section() != section {
                        if app.video.discover.worker.is_some() {
                            app.video.discover.worker = None;
                            app.video.discover.loading_label = None;
                        }
                        if app.video_preview_active()
                            || app.video.discover.preview_loading_url.is_some()
                        {
                            app.finish_video_preview();
                        }
                        if section != VideoSection::Study && app.media.session.is_video() {
                            if !app.video_playback_paused() {
                                app.toggle_pending_video_start();
                            }
                            app.media.player.set("pause", "yes");
                            app.save_media_position();
                            app.save_video_progress();
                        }
                        app.video.section = section;
                        app.video.directory_anchor = None;
                    }
                    if section == VideoSection::Discover
                        && (app.video.discover.active_channel.is_some()
                            || app.video.discover.search_results.is_some()
                            || app.video.discover.loading_label.is_some()
                            || app.video.discover.error.is_some())
                    {
                        app.video.discover.active_channel = None;
                        app.video.discover.search_results = None;
                        app.video.discover.loading_label = None;
                        app.video.discover.error = None;
                        app.video.discover.worker = None;
                    }
                }
                if tab == 2 {
                    app.video.tab = 0;
                    app.open_assistant(window, cx);
                    app.inputs
                        .textarea(crate::InputKey::Question)
                        .update(cx, |state, cx| state.focus(window, cx));
                } else {
                    window.focus(&app.focus, cx);
                }
            }

            Command::VideoText(mode) => {
                app.video.text_mode = mode;
                app.subtitle_text.borrow_mut().clear();
                app.video.transcript_selection = None;
                app.media.player.set_subtitles_visible(
                    app.video.captions_enabled
                        && mode == crate::app_state::VideoTextMode::Bilingual,
                );
                if app.video.follow
                    && let Some(i) = app.video.active
                {
                    app.video.center.request(i);
                }
            }
            Command::VideoFollow => {
                app.video.follow = !app.video.follow;
                if app.video.follow
                    && let Some(i) = app.video.active
                {
                    app.video.center.request(i);
                }
            }

            Command::VideoTranscriptMode(show) => {
                ensure!(app.page == "video", "请先进入视频学习");
                if app.video.transcript_open != show {
                    app.subtitle_text.borrow_mut().clear();
                }
                app.video.transcript_open = show;
                if !show
                    && app.video.follow
                    && let Some(i) = app.video.active
                {
                    app.video.center.request(i);
                }
                if let Some(reading) = &mut app.video.reading_restore {
                    reading.transcript_open = show;
                }
                app.focus.focus(window, cx);
            }

            Command::VideoCopyTranscript => {
                ensure!(app.page == "video", "请先进入视频学习");
                let selected = app.transcript_selection_text();
                ensure!(
                    selected.is_some() || !app.video.transcript.text.is_empty(),
                    "没有可复制的英文文稿"
                );
                let text = selected
                    .clone()
                    .unwrap_or_else(|| app.video.transcript.text.clone());
                let count = text.chars().count();
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                app.report_status(
                    FeedbackKind::Info,
                    if selected.is_some() {
                        format!("已复制选中文字 · {count} 字符")
                    } else {
                        format!(
                            "已复制英文全文 · {} 句，约 {} 词",
                            app.video.transcript.cue_count, app.video.transcript.word_count
                        )
                    },
                );
                app.focus.focus(window, cx);
            }

            Command::VideoAskTranscript => {
                ensure!(app.page == "video", "请先进入视频学习");
                ensure!(
                    !app.video.transcript.text.is_empty(),
                    "暂无英文全文，请先生成或导入英文字幕"
                );
                if let Some(selected) = app.transcript_selection_text() {
                    app.report_status(
                        FeedbackKind::Info,
                        "已添加选中文字和同一视频的英文全文背景".into(),
                    );
                    let sentence = app.transcript_selection_sentence();
                    app.add_transcript_question(selected, sentence, window, cx)?;
                    app.video.transcript_selection = None;
                } else {
                    // Use the exact cached English copy text. VideoAsk(All)
                    // includes bilingual cues, timestamps and legacy wrappers.
                    app.add_material_background(app.video.transcript.text.clone(), window, cx)?;
                    app.report_status(
                        FeedbackKind::Info,
                        "已添加英文全文引用；请在助手中检查引用并输入问题后发送".into(),
                    );
                }
            }

            Command::VideoAnnotate(index) => {
                ensure!(app.page == "video", "请先进入视频学习");
                ensure!(
                    !app.video.annotation_instance.is_empty(),
                    "视频尚未关联字幕实例，请稍后重试"
                );
                let cue = app.video.cues.get(index).context("字幕行不存在")?.clone();
                let original = clarora_gpui::annotations::cue_original(&cue);
                ensure!(!original.trim().is_empty(), "本句没有可批注的原文");
                // A live subtitle selection wins over the whole sentence, so
                // selecting one word or phrase (even across consecutive cues)
                // in the video script is enough.
                let selected = app
                    .subtitle_text
                    .borrow()
                    .annotation_selection_video()
                    .filter(|(first, ..)| *first == index);
                app.assistant.offer = None;
                app.subtitle_text.borrow_mut().clear();
                let (end, quote, cue_text) = if let Some((_, last, quote, combined)) = selected {
                    let last_end = app.video.cues.get(last).map(|c| c.end).unwrap_or(cue.end);
                    (last_end, quote, combined)
                } else {
                    (cue.end, original.clone(), original)
                };
                let anchor = clarora_gpui::annotations::Anchor {
                    start: cue.start,
                    end,
                    quote: quote.clone(),
                    cue_text,
                };
                // Re-annotating the same sentence edits its row instead of
                // stacking a duplicate chip under the same cue.
                let existing =
                    clarora_gpui::annotations::duplicate(&app.video.annotations, &anchor)
                        .map(|annotation| annotation.id.clone());
                let note = existing
                    .as_deref()
                    .and_then(|id| {
                        app.video
                            .annotations
                            .iter()
                            .find(|annotation| annotation.id == id)
                    })
                    .map(|annotation| annotation.note.clone())
                    .unwrap_or_default();
                app.video.annotation_editor = Some(app_state::AnnotationEditor {
                    id: existing,
                    anchor,
                    position: None,
                });
                app.set(crate::InputKey::VideoAnnotationQuote, quote, window, cx);
                app.set(crate::InputKey::VideoAnnotation, note, window, cx);
                let focus = app.inputs[crate::InputKey::VideoAnnotation]
                    .read(cx)
                    .focus_handle(cx);
                window.focus(&focus, cx);
            }

            Command::VideoAnnotationEdit(id) => {
                let annotation = app
                    .video
                    .annotations
                    .iter()
                    .find(|annotation| annotation.id == id)
                    .cloned()
                    .context("批注已不存在；请重新添加")?;
                app.video.annotation_editor = Some(app_state::AnnotationEditor {
                    id: Some(annotation.id.clone()),
                    anchor: annotation.anchor(),
                    position: None,
                });
                app.set(
                    crate::InputKey::VideoAnnotationQuote,
                    annotation.quote.clone(),
                    window,
                    cx,
                );
                app.set(
                    crate::InputKey::VideoAnnotation,
                    annotation.note,
                    window,
                    cx,
                );
                let focus = app.inputs[crate::InputKey::VideoAnnotation]
                    .read(cx)
                    .focus_handle(cx);
                window.focus(&focus, cx);
            }

            Command::VideoAnnotationSave => {
                ensure!(app.video.annotation_editor.is_some(), "批注输入框未打开");
                ensure!(!app.video.annotation_instance.is_empty(), "请先打开视频");
                let quote = app
                    .value(crate::InputKey::VideoAnnotationQuote, cx)
                    .trim()
                    .to_string();
                ensure!(!quote.is_empty(), "请填写要批注的短语或单词");
                let note = app.value(crate::InputKey::VideoAnnotation, cx);
                ensure!(!note.trim().is_empty(), "批注内容不能为空");
                {
                    let editor = app
                        .video
                        .annotation_editor
                        .as_ref()
                        .context("批注输入框未打开")?;
                    // Saving the same cue + phrase twice updates the existing
                    // row instead of stacking another underline on the cue.
                    let mut anchor = editor.anchor.clone();
                    anchor.quote = quote.clone();
                    let existing = editor.id.as_deref().and_then(|id| {
                        app.video
                            .annotations
                            .iter()
                            .find(|annotation| annotation.id == id)
                    });
                    let mut annotation = existing
                        .cloned()
                        .or_else(|| {
                            clarora_gpui::annotations::duplicate(&app.video.annotations, &anchor)
                                .cloned()
                        })
                        .unwrap_or_else(|| {
                            clarora_gpui::annotations::Annotation::new(
                                clarora_gpui::annotations::VIDEO,
                                &app.video.annotation_instance,
                                &anchor,
                                "",
                            )
                        });
                    ensure!(
                        annotation.target_id == app.video.annotation_instance,
                        "视频已切换，请重新批注"
                    );
                    annotation.start = editor.anchor.start;
                    annotation.end = editor.anchor.end;
                    annotation.quote = quote;
                    annotation.cue_text = editor.anchor.cue_text.trim().into();
                    annotation.note = note.trim().into();
                    annotation.updated_at = clarora_gpui::data::now();
                    clarora_gpui::annotations::save(&app.lib, &annotation)?;
                }
                app.video.annotation_editor = None;
                app.refresh_video_annotations();
                let instance = app.video.annotation_instance.clone();
                app.invalidate_card_notes_for_media(clarora_gpui::annotations::VIDEO, &instance);
                app.set(crate::InputKey::VideoAnnotation, String::new(), window, cx);
                app.set(
                    crate::InputKey::VideoAnnotationQuote,
                    String::new(),
                    window,
                    cx,
                );
                app.report_status(FeedbackKind::Info, "视频批注已保存".into());
            }

            Command::VideoAnnotationCancel => {
                app.video.annotation_editor = None;
                app.set(crate::InputKey::VideoAnnotation, String::new(), window, cx);
                app.set(
                    crate::InputKey::VideoAnnotationQuote,
                    String::new(),
                    window,
                    cx,
                );
            }

            Command::VideoAnnotationDelete(id) => {
                clarora_gpui::annotations::delete(&app.lib, &id)?;
                if app
                    .video
                    .annotation_editor
                    .as_ref()
                    .and_then(|editor| editor.id.as_deref())
                    == Some(id.as_str())
                {
                    app.video.annotation_editor = None;
                    app.set(crate::InputKey::VideoAnnotation, String::new(), window, cx);
                    app.set(
                        crate::InputKey::VideoAnnotationQuote,
                        String::new(),
                        window,
                        cx,
                    );
                }
                app.refresh_video_annotations();
                let instance = app.video.annotation_instance.clone();
                app.invalidate_card_notes_for_media(clarora_gpui::annotations::VIDEO, &instance);
                app.report_status(FeedbackKind::Info, "视频批注已删除".into());
            }

            Command::VideoCopySubtitle(index) => {
                let body = match index {
                    Some(index) => app
                        .video
                        .cues
                        .get(index)
                        .context("字幕已改变，请重试")?
                        .text
                        .clone(),
                    None => app
                        .video
                        .cues
                        .iter()
                        .map(|cue| cue.text.as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                };
                ensure!(!body.trim().is_empty(), "没有可复制的字幕");
                cx.write_to_clipboard(ClipboardItem::new_string(body));
                app.report_status(
                    FeedbackKind::Info,
                    match index {
                        Some(index) => format!("已复制第 {} 句字幕", index + 1),
                        None => format!("已复制全部 {} 句字幕", app.video.cues.len()),
                    },
                );
            }

            Command::VideoSubtitleExport => {
                ensure!(!app.video.cues.is_empty(), "请先生成字幕");
                let body = subtitles::srt(&app.video.cues);
                let picker = cx.prompt_for_new_path(&app.lib.root, Some("video-subtitles.srt"));
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(path))) = picker.await {
                        let result = fs::write(path, body);
                        let _ = this.update(cx, |this, cx| {
                            this.report_status(
                                if result.is_err() {
                                    FeedbackKind::Error
                                } else {
                                    FeedbackKind::Info
                                },
                                match result {
                                    Ok(()) => "SRT 字幕已导出".into(),
                                    Err(e) => format!("导出失败：{e}"),
                                },
                            );
                            cx.notify();
                        });
                    }
                })
                .detach();
            }

            Command::VideoDiscoverCategory(category) => {
                app.video.discover.category = category;
                app.video.discover.search_results = None;
                app.video.discover.active_channel = None;
                app.video.discover.error = None;
                app.video.discover.loading_label = None;
                app.video.discover.worker = None;
            }

            Command::VideoDiscoverSearch => {
                let query = app.value(crate::InputKey::VideoDiscoverSearch, cx);
                let trimmed = query.trim();
                if trimmed.is_empty() {
                    app.video.discover.search_results = None;
                    app.video.discover.active_channel = None;
                    app.video.discover.error = None;
                    app.video.discover.loading_label = None;
                    app.video.discover.worker = None;
                } else if app.video_home_domestic_search() {
                    let url = url::Url::parse_with_params(
                        "https://search.bilibili.com/all",
                        [("keyword", trimmed)],
                    )?;
                    cx.open_url(url.as_str());
                } else {
                    app.start_video_discover_search(trimmed.to_string());
                }
            }

            Command::VideoDiscoverClearSearch => {
                app.set(crate::InputKey::VideoDiscoverSearch, "", window, cx);
                app.video.discover.search_results = None;
                app.video.discover.active_channel = None;
                app.video.discover.error = None;
                app.video.discover.loading_label = None;
                app.video.discover.worker = None;
            }

            Command::VideoDiscoverOpenChannel(channel) => {
                app.start_video_discover_channel(channel);
            }

            Command::VideoDiscoverBackToChannels => {
                if app.video.discover.preview_loading_url.is_some() {
                    app.stop_video_discover_preview();
                }
                app.video.discover.active_channel = None;
                app.video.discover.error = None;
                app.video.discover.loading_label = None;
                app.video.discover.worker = None;
            }

            Command::VideoDiscoverPreview {
                watch_url,
                title,
                channel,
            } => {
                app.toggle_video_discover_preview(&watch_url, &title, &channel)?;
            }

            Command::VideoDiscoverStopPreview => {
                app.finish_video_preview();
                app.video.section = crate::app_state::VideoSection::Discover;
            }

            Command::VideoDiscoverDownload { watch_url, channel } => {
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "请完成或取消当前任务后再下载视频"
                );
                app.finish_video_preview();
                if clarora_gpui::video_discover::domestic::bili(&watch_url) {
                    let normalized = process::normalize_bilibili(&watch_url)?;
                    app.video.import_edit = Some(app_state::VideoImportDraft {
                        raw: normalized.clone(),
                        normalized: Some(normalized),
                        part: None,
                        group: app.video.group.clone(),
                    });
                    return app.open_video_import_dialog(window, cx);
                }
                let group = if !channel.trim().is_empty() {
                    channel.trim().to_string()
                } else if app.video.group != video_library::UNGROUPED {
                    app.video.group.clone()
                } else {
                    String::new()
                };
                let origin_revision = app.media.session.revision();
                if clarora_gpui::video_discover::domestic::daily_article(&watch_url) {
                    let title = app
                        .video
                        .discover
                        .active_channel
                        .iter()
                        .flat_map(|feed| &feed.videos)
                        .find(|item| item.watch_url == watch_url)
                        .map(|item| item.title.clone())
                        .unwrap_or_else(|| "英语新闻".into());
                    app.begin_scoped(
                        TaskScope::Application,
                        "正在导入中国日报视频…",
                        move |lib, cancel, _| {
                            let path = clarora_gpui::video_discover::domestic::import_daily(
                                &lib.root, &watch_url, &title, &cancel,
                            )?;
                            Ok(Outcome::DailyDownloaded(path, origin_revision, group))
                        },
                    );
                    return Ok(());
                }
                let browser = app.video.youtube_browser;
                app.begin_external_download(
                    process::VideoSource::YouTube,
                    watch_url,
                    browser,
                    origin_revision,
                    group,
                );
            }
        }
        Ok(())
    }
}

pub(in crate::domains) fn leave(app: &mut AppView, next: &str) {
    if app.page == "video" && next != "video" {
        app.stop_video_discover_preview();
        if app.video.discover.worker.is_some() {
            app.video.discover.worker = None;
            app.video.discover.loading_label = None;
        }
        // Suspend the file-bound request; preserve the page's repeat preference.
        app.reset_video_sentence_request();
    }
}
pub(in crate::domains) fn enter(app: &mut AppView) {
    app.restore_local_video();
}

impl AppView {
    pub(crate) fn restore_local_video(&mut self) {
        if self.page == "video"
            && let Some(path) = self.video.path.clone()
        {
            let trusted = self
                .video
                .collection
                .active()
                .and_then(|video| video.origin.as_ref())
                .is_none_or(|origin| {
                    clarora_gpui::video_source::media_matches_origin(&path, origin)
                });
            if trusted {
                self.open_continue(path, false);
            } else {
                self.video.path = None;
                self.report_status(
                    FeedbackKind::Error,
                    "视频尚未通过来源校验，请重新下载或重新关联该视频".into(),
                );
            }
        }
    }

    fn begin_video_translate(&mut self) -> Result<()> {
        ensure!(
            self.tasks.video_job.is_none(),
            "已有后台视频字幕任务，可先取消或等待完成"
        );
        ensure!(
            !(self.tasks.foreground.is_running() && self.tasks.chat_request.is_none()),
            "请先完成当前前台任务"
        );
        let video = self.media.session.path.clone().context("请先打开视频")?;
        video_subtitles::english_source(&self.video.cues)?;
        let source = self.video.cues.clone();
        let selected = self.video.collection.selected.clone();
        let favorite = self
            .video
            .collection
            .items
            .iter()
            .find(|candidate| {
                candidate.contains(&video)
                    && selected
                        .as_ref()
                        .is_none_or(|selected| &candidate.id == selected)
            })
            .or_else(|| {
                self.video
                    .collection
                    .items
                    .iter()
                    .find(|candidate| candidate.contains(&video))
            })
            .map(|candidate| candidate.id.clone());
        let favorite_id = favorite.clone().unwrap_or_default();
        let mut plan = video_jobs::Plan::translate_current(favorite_id.clone(), video, source);
        if !favorite_id.is_empty() {
            plan = plan.with_targets(&self.lib, &favorite_id)?;
        }
        let ui = self.ui_lang;
        let job = video_jobs::Job::start(self.lib.clone(), plan, self.tasks.downloads.clone());
        let language = ui.translation_name(job.translation_target);
        let title = match ui {
            UiLang::Zh => format!("生成{language}字幕"),
            UiLang::Es => format!("Generar subtítulos en {language}"),
        };
        let detail = ui.text(
            "正在准备英文字幕，后台翻译不阻塞学习助手…",
            "Preparando subtítulos en inglés en segundo plano…",
        );
        self.tasks.video_error.clear();
        self.tasks.video_notice = Some(TaskNotice::new(&title, detail));
        self.tasks.video_job = Some(job);
        Ok(())
    }

    pub(crate) fn poll_video_titles(&mut self) -> bool {
        let mut changed = false;
        if let Some(rx) = &self.tasks.title_events {
            let titles = rx.try_iter().collect::<Vec<_>>();
            for (base, title) in titles {
                let result = (|| -> Result<()> {
                    let mut videos = video_library::Collection::load(&self.lib)?;
                    if videos.update_title(&base, &title)? {
                        videos.save(&self.lib)?;
                        self.video.collection = videos;
                        if let Some(series) = self.video.series.as_mut().filter(|s| s.base == base)
                        {
                            series.title = title;
                            // Only persist when the active queue belongs to this source.
                            series.save(&self.lib)?;
                        }
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    self.report_status(FeedbackKind::Error, format!("更新视频标题失败：{error:#}"));
                }
                changed = true;
            }
        }
        changed
    }
}
