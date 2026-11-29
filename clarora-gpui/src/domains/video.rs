//! Video commands own their action effects and execution.
use super::*;
pub(super) enum Command {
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
    VideoFollow,
    VideoPanel(usize),
    VideoTools,
    VideoTranscriptMode(bool),
    VideoCopyTranscript,
    VideoAskTranscript,
    VideoSelect(String),
    VideoSelectFromStart(String),
    VideoRelink(String),
    VideoEpisodes(String),
    VideoRemove(String),
    VideoConfirmRemove,
    VideoSubtitleExport,
    VideoGroupFilter(String),
    VideoStar(String),
    VideoStarFilter,
    VideoGroupNew,
    VideoGroupRename,
    VideoGroupDelete,
    VideoSetGroup(String, String),
}
impl Command {
    pub(super) fn effects(&self, app: &AppView) -> Effects {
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
                        | Command::VideoStopSentenceRepeat
                        | Command::VideoSentence(..)
                        | Command::VideoPlayCue(..)
                )),
            leave_video_sentence: match self {
                Command::VideoTranscribe | Command::VideoTranscribeStronger => false,
                Command::VideoClearLoop | Command::VideoRemove(..) => true,
                _ => false,
            },
            ..Effects::default()
        }
    }
    pub(super) fn execute(
        self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        match self {
            Command::VideoTimelineSeek(time) => {
                if app.page == "video" && app.video.sentence_repeat.is_some() {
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
                    window.focus(&app.focus);
                    if app.video.fullscreen_owned {
                        window.toggle_fullscreen();
                    }
                }
            }

            Command::VideoExitFullscreen => app.leave_video_fullscreen(window, cx),

            Command::VideoCaptions => {
                ensure!(app.page == "video", "请先进入视频学习");
                let enabled = !app.video.captions_enabled;
                app.lib.set_setting(
                    "video_captions_enabled",
                    if enabled { "true" } else { "false" },
                )?;
                app.video.captions_enabled = enabled;
                if enabled && app.video.caption_source == VideoCaptionSource::Hidden {
                    app.video.caption_source = if app.video.cues.is_empty() {
                        VideoCaptionSource::Track
                    } else {
                        VideoCaptionSource::Transcript
                    };
                    app.media.player.set("sid", "auto");
                }
                app.media.player.set_subtitles_visible(enabled);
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
                    window.open_dialog(cx, move |dialog, window, _cx| {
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
                }
            }

            Command::VideoClearLoop => {
                app.media.session.loop_a = None;
                app.media.session.loop_b = None;
                if app.media.session.mode == PlaybackMode::Ab {
                    app.media.session.mode = PlaybackMode::Normal;
                }
            }

            Command::VideoRepeatCue => {
                app.start_video_sentence_repeat(None, None)?;
            }

            Command::VideoSentenceRepeat(index, total) => {
                app.start_video_sentence_repeat(index, total)?;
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
                        app.follow_video_repeat();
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
                    app.add_subtitle_question(text, window, cx)?;
                }
            }

            Command::VideoStar(key) => {
                let starred = clarora_gpui::video_stars::toggle(&app.lib, &key)?;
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
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "请完成或取消当前任务后再切换视频"
                );
                if app.select_source_only(&key, true, false)? {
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
                app.video.tools_open = false;
                app.report_status(FeedbackKind::Info, format!("已选择：{}", video.title));
            }

            Command::VideoSelectFromStart(key) => {
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "请完成或取消当前任务后再切换视频"
                );
                if app.select_source_only(&key, true, true)? {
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
                }
                app.video.tab = 1;
                app.video.tools_open = false;
            }

            Command::VideoRemove(key) => {
                ensure!(!app.tasks.foreground.is_running(), "请等待当前任务完成");
                let title = app
                    .video
                    .collection
                    .items
                    .iter()
                    .find(|v| v.id == key)
                    .context("该视频已移出收藏")?
                    .title
                    .clone();
                app.video.remove = Some(key);
                let ui = app.ui_lang;
                let view = cx.entity().downgrade();
                window.open_dialog(cx, move |dialog, window, cx| {
                    let confirm_view = view.clone();
                    let close_view = view.clone();
                    dialog
                        .title(ui.text("移除视频收藏？", "¿Quitar el vídeo de la biblioteca?"))
                        .confirm()
                        .w((window.viewport_size().width - px(32.)).min(px(480.)))
                        .margin_top(((window.viewport_size().height - px(280.)) / 2.).max(px(16.)))
                        .button_props(
                            DialogButtonProps::default()
                                .cancel_text(ui.text("取消", "Cancelar"))
                                .ok_text(ui.text("确认移除", "Confirmar eliminación"))
                                .ok_variant(ButtonVariant::Danger),
                        )
                        .child(div().text_sm().child(title.clone()))
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(ui.text("视频文件和字幕缓存会保留。移除当前视频会停止播放。", "Se conservan el archivo de vídeo y los subtítulos. Quitar el vídeo actual detendrá la reproducción.")),
                        )
                        .on_ok(move |_, window, cx| {
                            confirm_view
                                .update(cx, |this, cx| {
                                    this.handle(Action::VideoConfirmRemove, window, cx);
                                    this.video.remove.is_none()
                                })
                                .unwrap_or(true)
                        })
                        .on_close(move |_, _, cx| {
                            let _ = close_view.update(cx, |this, cx| {
                                this.video.remove = None;
                                cx.notify();
                            });
                        })
                });
            }

            Command::VideoConfirmRemove => {
                ensure!(!app.tasks.foreground.is_running(), "请等待当前任务完成");
                let key = app.video.remove.clone().context("请重新选择要移除的视频")?;
                let mut videos = video_library::Collection::load(&app.lib)?;
                if let Some(job) = app.tasks.video_job.as_ref().filter(|j| j.source_id == key) {
                    job.cancel.store(true, Ordering::SeqCst);
                }
                let video = videos.remove(&key)?;
                videos.save(&app.lib)?;
                app.video.collection = videos;
                app.video.remove = None;
                app.clear_removed_video_playback(std::slice::from_ref(&video), window, cx)?;
                app.video.tab = 3;
                app.report_status(
                    FeedbackKind::Info,
                    format!("已移除「{}」收藏，视频和字幕文件保留", video.title),
                );
            }

            Command::VideoPanel(tab) => {
                app.video.remove = None;
                ensure!(tab < 4, "无效学习面板");
                app.video.tab = tab;
                if tab == 2 {
                    app.video.tab = 0;
                    app.open_assistant(window, cx);
                    app.inputs["question"].update(cx, |state, cx| state.focus(window, cx));
                } else {
                    window.focus(&app.focus);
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
                app.video.tab = 0;
                app.focus.focus(window);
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
                app.focus.focus(window);
            }

            Command::VideoAskTranscript => {
                ensure!(app.page == "video", "请先进入视频学习");
                ensure!(
                    !app.video.transcript.text.is_empty(),
                    "暂无英文全文，请先生成或导入英文字幕"
                );
                if let Some(selected) = app.transcript_selection_text() {
                    app.add_transcript_question(selected, window, cx)?;
                    app.video.transcript_selection = None;
                    app.report_status(
                        FeedbackKind::Info,
                        "已添加选中文字和同一视频的英文全文背景".into(),
                    );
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
        }
        Ok(())
    }
}

impl AppView {
    /// Follow group renames recorded while an import task was in flight and
    /// fall back to the ungrouped bucket if the target was deleted.
    pub(crate) fn resolve_import_group(&self, group: &str) -> String {
        if self.video.import_active
            && let Some(draft) = &self.video.import_draft
        {
            return if draft.group.is_empty() {
                String::new()
            } else {
                draft.group.clone()
            };
        }
        let mut current = group.to_owned();
        let mut seen = std::collections::BTreeSet::new();
        while seen.insert(current.clone()) {
            let Some(next) = self.video.group_aliases.get(&current) else {
                break;
            };
            current.clone_from(next);
        }
        if !current.is_empty() && self.video.collection.has_group(&current) {
            current
        } else {
            String::new()
        }
    }

    pub(crate) fn begin_video_link_import(
        &mut self,
        link: &str,
        parts_only: bool,
        group: String,
        selected_part: Option<usize>,
    ) -> Result<()> {
        ensure!(self.page == "video", "请先进入视频学习");
        ensure!(
            !self.tasks.foreground.is_running(),
            "请完成或取消当前任务后再导入视频"
        );
        ensure!(
            !link.trim().is_empty(),
            "请先粘贴视频链接或输入 BV / av 编号"
        );
        let parsed = process::normalize_video_link(link)?;
        if selected_part.is_some() && !matches!(parsed, process::VideoLink::Bilibili(_)) {
            anyhow::bail!("该来源没有可选分P，请直接下载");
        }
        let normalized = match &parsed {
            process::VideoLink::External(_, url) | process::VideoLink::Bilibili(url) => {
                Some(url.clone())
            }
        };
        self.video.import_draft = Some(app_state::VideoImportDraft {
            raw: link.to_owned(),
            normalized,
            part: selected_part,
            group: group.clone(),
        });
        self.video.import_recovery = None;
        self.video.import_active = true;
        match parsed {
            process::VideoLink::External(source, url) => {
                ensure!(!parts_only, "{} 视频请点击「下载并导入」", source.label());
                self.begin_external_download(
                    source,
                    url,
                    if source == process::VideoSource::YouTube {
                        self.video.youtube_browser
                    } else {
                        None
                    },
                    self.media.session.revision(),
                    group,
                );
            }
            process::VideoLink::Bilibili(url) => {
                let origin = self.media.session.revision();
                let previous = self.video.series.clone();
                let downloads = self.tasks.downloads.clone();
                let (scope, label) = if parts_only {
                    (TaskScope::Material, "正在读取 bilibili 分P列表…")
                } else {
                    (TaskScope::Application, "正在识别分P并导入所选集…")
                };
                self.begin_scoped(scope, label, move |lib, cancel, _| {
                    let mut series = bilibili::fetch(&url, &cancel)?;
                    if let Some(previous) = previous.filter(|p| p.base == series.base) {
                        for part in &mut series.parts {
                            part.path = previous
                                .parts
                                .iter()
                                .find(|p| p.number == part.number)
                                .and_then(|p| p.path.clone());
                        }
                        if parts_only {
                            series.current = previous.current.filter(|i| *i < series.parts.len());
                        }
                    }
                    if parts_only {
                        return Ok(Outcome::Parts(series));
                    }
                    if let Some(index) = selected_part {
                        ensure!(index < series.parts.len(), "所选分P不存在，请重新读取选集");
                        series.requested = index;
                    }
                    let index = series.requested;
                    let target = match video_library::Collection::load(&lib) {
                        Ok(videos) => {
                            let favorite = videos
                                .items
                                .iter()
                                .find(|video| {
                                    video
                                        .series
                                        .as_ref()
                                        .is_some_and(|candidate| candidate.base == series.base)
                                })
                                .map(|video| video.id.clone());
                            match favorite {
                                Some(favorite) => {
                                    let part = clarora_gpui::video_model::PartKey::BilibiliPart(
                                        series.parts.get(index).context("分P不存在")?.number,
                                    );
                                    let slot = series
                                        .parts
                                        .get(index)
                                        .and_then(|part| part.path.clone())
                                        .or_else(|| {
                                            series.url(index).ok().and_then(|_url| {
                                                clarora_gpui::video_source::Origin::from_bilibili_series(&series, index)
                                                    .ok()
                                                    .and_then(|origin| origin.restore_path(&lib).ok())
                                            })
                                        })
                                        .context("无法确定分P下载槽位")?;
                                    Some(
                                        clarora_gpui::video_model::ensure_target_slot(
                                            &lib, &favorite, &part, &slot,
                                        )
                                        .map_err(anyhow::Error::msg)?,
                                    )
                                }
                                None => None,
                            }
                        }
                        Err(_) => None,
                    };
                    let path = downloads.obtain(&lib, &series, index, &cancel)?;
                    Ok(Outcome::PartVideo {
                        series,
                        index,
                        path,
                        target,
                        origin,
                        from_end: false,
                        resume: false,
                        group,
                    })
                });
            }
        }
        if !self.tasks.foreground.is_running() {
            self.video.import_active = false;
            anyhow::bail!("{}", self.status);
        }
        Ok(())
    }

    /// Import several pasted links in one task. Each link uses its own
    /// bilibili `?p=` part; the single-link dialog keeps the explicit part
    /// picker. Successful downloads are kept even if another link fails.
    pub(crate) fn begin_video_links_import(
        &mut self,
        links: &[String],
        group: String,
    ) -> Result<()> {
        ensure!(self.page == "video", "请先进入视频学习");
        ensure!(
            !self.tasks.foreground.is_running(),
            "请完成或取消当前任务后再导入视频"
        );
        ensure!(!links.is_empty(), "请先粘贴至少一个视频链接");
        ensure!(links.len() <= 50, "一次最多导入 50 个视频链接");
        let mut seen = std::collections::BTreeSet::new();
        let mut raw = Vec::new();
        let mut normalized = Vec::new();
        for link in links {
            let parsed = process::normalize_video_link(link)
                .with_context(|| format!("视频链接无效：{}", link.trim()))?;
            let url = match parsed {
                process::VideoLink::External(_, url) | process::VideoLink::Bilibili(url) => url,
            };
            if seen.insert(url.clone()) {
                raw.push(link.trim().to_owned());
                normalized.push(url);
            }
        }
        ensure!(!raw.is_empty(), "没有可导入的视频链接");
        self.video.import_draft = Some(app_state::VideoImportDraft {
            raw: raw.join("\n"),
            normalized: normalized.first().cloned(),
            part: None,
            group: group.clone(),
        });
        self.video.import_recovery = None;
        self.video.import_active = true;
        let downloads = self.tasks.downloads.clone();
        let browser = self.video.youtube_browser;
        let origin = self.media.session.revision();
        let count = raw.len();
        self.begin_scoped(
            TaskScope::Application,
            &format!("正在导入 {count} 个视频…"),
            move |lib, cancel, report| {
                let mut videos = Vec::new();
                let mut failed = Vec::new();
                for link in &raw {
                    if cancel.load(Ordering::SeqCst) {
                        break;
                    }
                    let _ = report.send(TaskUpdate::VideoDownloadProgress(None));
                    let result = (|| -> Result<video_jobs::DownloadedVideo> {
                        match process::resolve_video_link(link, &cancel)? {
                            process::VideoLink::External(source, url) => {
                                let (path, used_credentials) =
                                    process::download_external_with_progress(
                                        source,
                                        &lib.root,
                                        &url,
                                        if source == process::VideoSource::YouTube {
                                            browser
                                        } else {
                                            None
                                        },
                                        &cancel,
                                        crate::task_controller::video_download_reporter(&report),
                                    )?;
                                let origin =
                                    clarora_gpui::video_source::Origin::from_link_for_path(
                                        &process::VideoLink::External(source, url),
                                        &path,
                                        used_credentials,
                                    )
                                    .ok();
                                if let Some(origin) = &origin {
                                    clarora_gpui::video_source::stamp_path(&path, origin);
                                }
                                Ok(video_jobs::DownloadedVideo {
                                    path,
                                    series: None,
                                    origin,
                                })
                            }
                            process::VideoLink::Bilibili(url) => {
                                let mut series = bilibili::fetch(&url, &cancel)?;
                                let index = series.requested;
                                let path = downloads.obtain(&lib, &series, index, &cancel)?;
                                series.parts[index].path = Some(path.clone());
                                let origin =
                                    clarora_gpui::video_source::Origin::from_bilibili_series(
                                        &series, index,
                                    )
                                    .ok();
                                Ok(video_jobs::DownloadedVideo {
                                    path,
                                    series: Some(series),
                                    origin,
                                })
                            }
                        }
                    })();
                    match result {
                        Ok(video) => videos.push(video),
                        Err(_) if cancel.load(Ordering::SeqCst) => break,
                        Err(error) => failed.push((link.clone(), format!("{error:#}"))),
                    }
                }
                Ok(Outcome::VideoBatch {
                    videos,
                    failed,
                    group,
                    origin,
                })
            },
        );
        if !self.tasks.foreground.is_running() {
            self.video.import_active = false;
            anyhow::bail!("{}", self.status);
        }
        Ok(())
    }

    fn begin_external_download(
        &mut self,
        source: process::VideoSource,
        url: String,
        browser: Option<process::YoutubeBrowser>,
        origin_revision: u64,
        group: String,
    ) {
        let started = self.begin_scoped(
            TaskScope::Application,
            &format!("正在下载 {} 视频…", source.label()),
            move |lib, cancel, report| {
                let (source, url) = match process::resolve_video_link(&url, &cancel)? {
                    process::VideoLink::External(source, url) => (source, url),
                    process::VideoLink::Bilibili(_) => {
                        anyhow::bail!("视频来源在下载前发生了变化")
                    }
                };
                match process::download_external_with_progress(
                    source,
                    &lib.root,
                    &url,
                    browser,
                    &cancel,
                    crate::task_controller::video_download_reporter(&report),
                ) {
                    Ok((path, used_credentials)) => {
                        let video_origin = clarora_gpui::video_source::Origin::from_link_for_path(
                            &process::VideoLink::External(source, url),
                            &path,
                            used_credentials,
                        )
                        .ok();
                        if let Some(origin) = &video_origin {
                            clarora_gpui::video_source::stamp_path(&path, origin);
                        }
                        Ok(Outcome::VideoDownloaded(
                            path,
                            video_origin,
                            origin_revision,
                            group,
                            source,
                        ))
                    }
                    Err(error)
                        if source == process::VideoSource::YouTube
                            && process::should_prompt_video_auth(browser, &error) =>
                    {
                        Ok(Outcome::VideoAuthRequired(
                            url,
                            origin_revision,
                            group,
                            source,
                        ))
                    }
                    Err(error) => Err(error),
                }
            },
        );
        if started {
            self.video.import_active = true;
        }
    }
    fn open_video_group_dialog(
        &mut self,
        group: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ui = self.ui_lang;
        let title = if group.is_some() {
            ui.text("重命名视频分组", "Cambiar nombre del grupo de vídeos")
        } else {
            ui.text("新建视频分组", "Nuevo grupo de vídeos")
        };
        let current = group.clone().unwrap_or_default();
        self.set("video_group_name", current, window, cx);
        let input = self.inputs["video_group_name"].clone();
        let view = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, window, _cx| {
            let view = view.clone();
            let group = group.clone();
            let input = input.clone();
            let ok_input = input.clone();
            let ok_view = view.clone();
            let ok_group = group.clone();
            dialog
                .title(title)
                .confirm()
                .w((window.viewport_size().width - px(32.)).min(px(440.)))
                .button_props(
                    DialogButtonProps::default()
                        .cancel_text(ui.text("取消", "Cancelar"))
                        .ok_text(ui.text("保存", "Guardar")),
                )
                .child(div().w_full().child(Input::new(&input)))
                .on_ok(move |_, _, cx| {
                    let name = ok_input.read(cx).value().to_string();
                    ok_view
                        .update(cx, |this, cx| {
                            let result = if let Some(group) = &ok_group {
                                this.rename_video_group(group, &name)
                            } else {
                                this.create_video_group(&name)
                            };
                            match result {
                                Ok(()) => {
                                    cx.notify();
                                    true
                                }
                                Err(error) => {
                                    this.report_status(
                                        FeedbackKind::Error,
                                        format!("保存视频分组失败：{error:#}"),
                                    );
                                    cx.notify();
                                    false
                                }
                            }
                        })
                        .unwrap_or(true)
                })
        });
        self.inputs["video_group_name"].update(cx, |input, cx| input.focus(window, cx));
    }
    fn create_video_group(&mut self, name: &str) -> Result<()> {
        let mut collection = video_library::Collection::load(&self.lib)?;
        let group = collection.create_group(name)?;
        collection.save(&self.lib)?;
        self.video.collection = collection;
        self.video.group = group.clone();
        self.video.group_aliases.remove(&group);
        self.lib.set_setting("video_group_filter", &group)?;
        self.report_status(FeedbackKind::Info, format!("已创建视频分组“{group}”"));
        Ok(())
    }
    pub(crate) fn rename_video_group(&mut self, old: &str, name: &str) -> Result<()> {
        let mut collection = video_library::Collection::load(&self.lib)?;
        let new = collection.rename_group(old, name)?;
        collection.save(&self.lib)?;
        self.video.collection = collection;
        if old != new {
            self.video.group_aliases.insert(old.to_owned(), new.clone());
            for draft in [
                self.video.import_draft.as_mut(),
                self.video.import_recovery.as_mut(),
            ]
            .into_iter()
            .flatten()
            {
                if draft.group == old {
                    draft.group = new.clone();
                }
            }
        }
        if self.video.group == old {
            self.video.group = new.clone();
            self.lib.set_setting("video_group_filter", &new)?;
        }
        self.report_status(FeedbackKind::Info, format!("已重命名为“{new}”"));
        Ok(())
    }
    pub(crate) fn delete_video_group(&mut self, group: &str) -> Result<()> {
        let (moved, _) = self.delete_video_group_records(group, false)?;
        self.report_status(
            FeedbackKind::Info,
            format!("已删除视频分组；{moved} 个视频变为未分组"),
        );
        Ok(())
    }

    pub(crate) fn delete_video_group_and_videos(
        &mut self,
        group: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let (_, removed) = self.delete_video_group_records(group, true)?;
        let active = self
            .video
            .path
            .as_ref()
            .is_some_and(|path| removed.iter().any(|video| video.contains(path)));
        self.clear_removed_video_playback(&removed, window, cx)?;
        if active {
            self.video.tab = 3;
        }
        self.report_status(
            FeedbackKind::Info,
            format!(
                "已删除视频分组和 {} 个视频收藏；视频和字幕文件保留",
                removed.len()
            ),
        );
        Ok(())
    }

    fn delete_video_group_records(
        &mut self,
        group: &str,
        delete_videos: bool,
    ) -> Result<(usize, Vec<video_library::Video>)> {
        let mut collection = video_library::Collection::load(&self.lib)?;
        let removed = if delete_videos {
            collection
                .items
                .iter()
                .filter(|video| video.group == group)
                .cloned()
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        for video in &removed {
            if let Some(job) = self
                .tasks
                .video_job
                .as_ref()
                .filter(|job| job.source_id == video.id)
            {
                job.cancel.store(true, Ordering::SeqCst);
            }
            collection.remove(&video.id)?;
        }
        let moved = collection.remove_group(group)?;
        collection.save(&self.lib)?;
        self.video.collection = collection;
        self.video
            .group_aliases
            .insert(group.to_owned(), String::new());
        for draft in [
            self.video.import_draft.as_mut(),
            self.video.import_recovery.as_mut(),
        ]
        .into_iter()
        .flatten()
        {
            if draft.group == group {
                draft.group.clear();
            }
        }
        if self.video.group == group {
            self.video.group.clear();
            self.lib.set_setting("video_group_filter", "")?;
        }
        Ok((moved, removed))
    }

    fn clear_removed_video_playback(
        &mut self,
        removed: &[video_library::Video],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(path) = self.video.path.as_ref() else {
            return Ok(());
        };
        if !removed.iter().any(|video| video.contains(path)) {
            return Ok(());
        }
        self.leave_video_fullscreen(window, cx);
        self.media.player.command(["stop"]);
        self.media.snapshot = Playback::default();
        self.media.release();
        self.video.path = None;
        self.video.series = None;
        self.video.set_cues(vec![]);
        self.refresh_saved_ranges();
        self.video.active = None;
        self.video.material = None;
        self.video.material_error.clear();
        self.media.session.loop_a = None;
        self.media.session.loop_b = None;
        self.media.session.mode = PlaybackMode::Normal;
        self.media.session.end_handled = true;
        self.output.clear();
        self.chat.reasoning.clear();
        self.lib.set_setting("bilibili_series", "")?;
        self.lib.set_setting("last_video_position", "")?;
        Ok(())
    }

    fn confirm_video_group_delete(
        &mut self,
        group: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ui = self.ui_lang;
        let count = self.video.collection.group_count(&group);
        let view = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, window, cx| {
            let view = view.clone();
            let group = group.clone();
            let dialog = dialog
                .title(ui.text("删除这个视频分组？", "¿Eliminar el grupo de vídeos?"))
                .w((window.viewport_size().width - px(32.)).min(px(480.)))
                .margin_top(((window.viewport_size().height - px(280.)) / 2.).max(px(16.)))
                .child(div().text_sm().child(format!("{} {group}", ui.text("分组：", "Grupo:"))));
            if count == 0 {
                let confirm = view.clone();
                return dialog
                    .confirm()
                    .button_props(
                        DialogButtonProps::default()
                            .cancel_text(ui.text("取消", "Cancelar"))
                            .ok_text(ui.text("删除分组", "Eliminar grupo"))
                            .ok_variant(ButtonVariant::Danger),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text("这个分组没有视频，删除后不会影响其他内容。", "El grupo está vacío. Puedes eliminarlo sin afectar al resto de la biblioteca.")),
                    )
                    .on_ok(move |_, _, cx| {
                        confirm
                            .update(cx, |this, cx| match this.delete_video_group(&group) {
                                Ok(()) => {
                                    cx.notify();
                                    true
                                }
                                Err(error) => {
                                    this.report_status(
                                        FeedbackKind::Error,
                                        format!("删除视频分组失败：{error:#}"),
                                    );
                                    cx.notify();
                                    false
                                }
                            })
                            .unwrap_or(true)
                    });
            }
            let keep_view = view.clone();
            let all_view = view.clone();
            let keep_group = group.clone();
            let all_group = group.clone();
            dialog
                .overlay_closable(false)
                .close_button(false)
                .on_cancel(|_, _, _| true)
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "组内 {count} 个视频可以只移出分组，也可以连同收藏一起移除；两种方式都会保留视频和字幕文件。"
                        )),
                )
                .footer(move |_, _, _, _| {
                    vec![
                        Button::new("video-group-delete-cancel")
                            .label(ui.text("取消", "Cancelar"))
                            .on_click(|_, window, cx| window.close_dialog(cx))
                            .into_any_element(),
                        Button::new("video-group-delete-keep")
                            .label(ui.text("仅删除分组", "Eliminar solo el grupo"))
                            .on_click({
                                let view = keep_view.clone();
                                let group = keep_group.clone();
                                move |_, window, cx| {
                                    let close = view
                                        .update(cx, |this, cx| {
                                            match this.delete_video_group(&group) {
                                                Ok(()) => {
                                                    cx.notify();
                                                    true
                                                }
                                                Err(error) => {
                                                    this.report_status(
                                                        FeedbackKind::Error,
                                                        format!("删除视频分组失败：{error:#}"),
                                                    );
                                                    cx.notify();
                                                    false
                                                }
                                            }
                                        })
                                        .unwrap_or(true);
                                    if close {
                                        window.close_dialog(cx);
                                    }
                                }
                            })
                            .into_any_element(),
                        Button::new("video-group-delete-all")
                            .label(format!("删除分组和 {count} 个视频"))
                            .danger()
                            .on_click({
                                let view = all_view.clone();
                                let group = all_group.clone();
                                move |_, window, cx| {
                                    let close = view
                                        .update(cx, |this, cx| {
                                            match this
                                                .delete_video_group_and_videos(&group, window, cx)
                                            {
                                                Ok(()) => {
                                                    cx.notify();
                                                    true
                                                }
                                                Err(error) => {
                                                    this.report_status(
                                                        FeedbackKind::Error,
                                                        format!(
                                                            "删除视频分组和视频失败：{error:#}"
                                                        ),
                                                    );
                                                    cx.notify();
                                                    false
                                                }
                                            }
                                        })
                                        .unwrap_or(true);
                                    if close {
                                        window.close_dialog(cx);
                                    }
                                }
                            })
                            .into_any_element(),
                    ]
                })
        });
    }

    fn show_video_auth(
        &mut self,
        url: String,
        origin: u64,
        group: String,
        source: process::VideoSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, window, cx| {
            let mut browsers = div().flex().flex_wrap().gap_2();
            for browser in process::YOUTUBE_BROWSERS {
                let weak = view.clone();
                let retry_url = url.clone();
                let retry_group = group.clone();
                let browser = *browser;
                let button =
                    Button::new(SharedString::from(format!("video-auth-{}", browser.id())));
                let button = if cfg!(windows) && browser == process::YoutubeBrowser::Firefox {
                    button.label("Firefox（推荐）").primary()
                } else {
                    button.label(browser.label()).outline()
                };
                browsers = browsers.child(button.on_click(move |_, window, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                let _ =
                                    this.lib.set_setting("youtube_cookie_browser", browser.id());
                                this.video.youtube_browser = Some(browser);
                                let group = this.resolve_import_group(&retry_group);
                                this.begin_external_download(
                                    source,
                                    retry_url.clone(),
                                    Some(browser),
                                    origin,
                                    group,
                                );
                                cx.notify();
                            });
                            window.close_dialog(cx);
                        }),
                );
            }
            let instructions = if cfg!(windows) {
                format!(
                    "推荐在 Firefox 普通窗口打开 {} 并登录。也可以选择已登录的其他浏览器，部分 Chrome、Edge 等浏览器的 Cookie 可能受加密保护而无法读取。",
                    source.label()
                )
            } else {
                format!(
                    "请先在浏览器中打开 {} 并登录或刷新页面，再选择该浏览器重试。",
                    source.label()
                )
            };
            dialog
                .title(format!("{} 需要浏览器验证", source.label()))
                .alert()
                .w((window.viewport_size().width - px(32.)).min(px(520.)))
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("关闭")
                        .ok_variant(ButtonVariant::Secondary),
                )
                .child(div().text_sm().child(instructions))
                .child(browsers)
                .child(div().text_xs().text_color(cx.theme().muted_foreground).child(
                    "Cookie 由本机 yt-dlp 使用。应用会记住浏览器，你可在「导入视频」弹窗中清除。",
                ))
        });
    }
}

// Completion policy belongs to this domain: cancellation may race a durable commit.
pub(super) enum Completed {
    Parts(bilibili::Series),
    PartVideo {
        series: bilibili::Series,
        index: usize,
        path: PathBuf,
        target: Option<clarora_gpui::video_model::TargetToken>,
        origin: u64,
        from_end: bool,
        resume: bool,
        group: String,
    },
    VideoTranslated {
        video: PathBuf,
        path: String,
        source: Vec<Cue>,
        cues: Vec<Cue>,
        favorite_id: String,
    },
    VideoDownloaded(
        PathBuf,
        Option<clarora_gpui::video_source::Origin>,
        u64,
        String,
        process::VideoSource,
    ),
    VideoAuthRequired(String, u64, String, process::VideoSource),
    VideoSourceReady {
        key: String,
        path: PathBuf,
        play: bool,
        from_start: bool,
    },
    VideoBatch {
        videos: Vec<video_jobs::DownloadedVideo>,
        failed: Vec<(String, String)>,
        group: String,
        origin: u64,
    },
    ClipSaved,
}
impl Completed {
    pub(super) fn apply(
        self,
        app: &mut AppView,
        context: &mut Completion,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) {
        match self {
            Completed::Parts(series) if !context.cancelled => {
                app.report_status(
                    FeedbackKind::Info,
                    format!("已识别 {} P，点击列表选集播放", series.parts.len()),
                );
                if let Err(e) = series.save(&app.lib) {
                    app.report_status(FeedbackKind::Error, format!("保存分P列表失败：{e}"));
                }
                let key = clarora_gpui::video_model::parts_key_for_series_lib(
                    &app.lib,
                    &app.video.collection,
                    &series,
                )
                .ok()
                .flatten()
                .unwrap_or_else(|| video_progress::series_key(&series));
                app.video.series = Some(series);
                if app.video.parts_series_key.as_deref() != Some(&key) {
                    app.video.parts_series_key = Some(key);
                    app.restore_parts_anchor(app.video.parts_series_key.as_deref());
                }
                if app.page == "video" {
                    app.video.tab = 1;
                }
            }

            Completed::VideoAuthRequired(url, origin, group, source) => {
                if context.cancelled {
                    app.report_status(
                        FeedbackKind::Info,
                        format!("已取消 {} 视频导入", source.label()),
                    );
                } else {
                    app.report_status(
                        FeedbackKind::Error,
                        format!("{} 需要浏览器验证，请选择 Cookie 重试", source.label()),
                    );
                    let group = app.resolve_import_group(&group);
                    app.show_video_auth(url, origin, group, source, window, cx);
                }
            }

            Completed::VideoSourceReady {
                key,
                path,
                play,
                from_start,
            } => {
                if context.cancelled {
                    app.report_status(FeedbackKind::Info, "已取消视频下载".into());
                } else {
                    match video_library::Collection::load(&app.lib) {
                        Ok(videos) => {
                            app.video.collection = videos;
                            if app.page == "video" && play {
                                app.save_media_position();
                                app.save_video_progress();
                                let opened = if from_start {
                                    app.open_from_start(path, true)
                                } else {
                                    app.open_continue(path, true)
                                };
                                if opened {
                                    app.video.tools_open = false;
                                    app.report_status(
                                        FeedbackKind::Info,
                                        "视频已下载，学习资料已接回".into(),
                                    );
                                }
                            }
                        }
                        Err(error) => app.report_status(
                            FeedbackKind::Error,
                            format!("视频已下载，但重新载入收藏失败：{error:#}"),
                        ),
                    }
                }
                let _ = key;
            }

            Completed::VideoDownloaded(path, video_origin, origin, group, source) => {
                if context.cancelled {
                    // A finished download stays in the reusable cache; a real cancel
                    // during yt-dlp is cleaned up before it returns.
                    app.report_status(
                        FeedbackKind::Info,
                        format!("已取消 {} 视频导入", source.label()),
                    );
                } else {
                    let group = app.resolve_import_group(&group);
                    let activate = app.page == "video" && app.media.session.revision() == origin;
                    let result = if activate {
                        app.save_media_position();
                        app.save_video_progress();
                        app.open_downloaded_video_with_origin(path, &group, video_origin)
                            .then_some(())
                            .context(app.status.clone())
                    } else {
                        (|| -> Result<()> {
                            let mut videos = video_library::Collection::load(&app.lib)?;
                            videos.add_in_group_with_origin(
                                std::slice::from_ref(&path),
                                None,
                                &group,
                                video_origin.as_ref(),
                            )?;
                            videos.save(&app.lib)?;
                            app.video.collection = videos;
                            Ok(())
                        })()
                    };
                    match result {
                        Ok(()) if activate => {
                            app.video.tab = 3;
                            app.video.tools_open = false;
                            app.report_status(
                                FeedbackKind::Info,
                                format!("已导入 {} 视频，可在“我的视频”切换", source.label()),
                            );
                        }
                        Ok(()) => app.report_status(
                            FeedbackKind::Info,
                            format!(
                                "{} 视频已导入，返回视频页可在“我的视频”播放",
                                source.label()
                            ),
                        ),
                        Err(error) => app.report_status(
                            FeedbackKind::Error,
                            format!("{} 视频导入失败：{error:#}", source.label()),
                        ),
                    }
                }
            }

            Completed::VideoBatch {
                videos,
                failed,
                group,
                origin,
            } => {
                if context.cancelled {
                    app.report_status(FeedbackKind::Info, "已取消批量视频导入".into());
                } else {
                    let group = app.resolve_import_group(&group);
                    type BatchResult = (
                        usize,
                        Option<(PathBuf, Option<clarora_gpui::video_source::Origin>)>,
                    );
                    let result = (|| -> Result<BatchResult> {
                        if videos.is_empty() {
                            return Ok((0, None));
                        }
                        let mut collection = video_library::Collection::load(&app.lib)?;
                        let mut ids = std::collections::BTreeSet::new();
                        let mut first = None;
                        for video in &videos {
                            let added = collection.add_in_group_with_origin(
                                std::slice::from_ref(&video.path),
                                video.series.as_ref(),
                                &group,
                                video.origin.as_ref(),
                            )?;
                            ids.extend(added);
                            if first.is_none() {
                                first = Some((video.path.clone(), video.origin.clone()));
                            }
                        }
                        collection.save(&app.lib)?;
                        app.video.collection = collection;
                        Ok((ids.len(), first))
                    })();
                    match result {
                        Ok((count, first)) => {
                            let activate = app.page == "video"
                                && app.media.session.revision() == origin
                                && first.is_some();
                            if activate {
                                app.save_media_position();
                                app.save_video_progress();
                                if let Some((path, video_origin)) = first {
                                    app.open_downloaded_video_with_origin(
                                        path,
                                        &group,
                                        video_origin,
                                    );
                                    app.video.tab = 3;
                                    app.video.tools_open = false;
                                }
                            }
                            if failed.is_empty() {
                                app.report_status(
                                    FeedbackKind::Info,
                                    if activate {
                                        format!("已导入 {count} 个视频，可在“我的视频”切换")
                                    } else {
                                        format!("已导入 {count} 个视频，返回视频页可播放")
                                    },
                                );
                            } else {
                                let raw = failed
                                    .iter()
                                    .map(|(link, _)| link.as_str())
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                app.video.import_recovery = Some(app_state::VideoImportDraft {
                                    raw,
                                    normalized: None,
                                    part: None,
                                    group,
                                });
                                let detail = failed
                                    .first()
                                    .map(|(_, error)| error.as_str())
                                    .unwrap_or("未知错误");
                                app.report_status(
                                    FeedbackKind::Error,
                                    format!(
                                        "已导入 {count} 个视频，{} 个失败：{detail}",
                                        failed.len()
                                    ),
                                );
                            }
                        }
                        Err(error) => {
                            app.video.import_recovery = app.video.import_draft.clone();
                            app.report_status(
                                FeedbackKind::Error,
                                format!("批量视频导入失败：{error:#}"),
                            );
                        }
                    }
                }
            }

            Completed::PartVideo {
                mut series,
                index,
                path,
                target,
                origin,
                from_end,
                resume,
                group,
            } => {
                if context.cancelled {
                    app.report_status(FeedbackKind::Info, "已取消分P下载".into());
                } else {
                    let group = app.resolve_import_group(&group);
                    series.parts[index].path = Some(path.clone());
                    let position = if resume {
                        app.part_resume_position(&series, index).unwrap_or(0.)
                    } else {
                        0.
                    };
                    let reading = if resume {
                        app.part_reading(&series, index)
                    } else {
                        None
                    };
                    // A downloaded part may complete after leaving and returning
                    // to the same file, or after selecting another empty source.
                    // Only the initiating playback generation may activate it;
                    // the shared cache and collection still keep completed files.
                    let activate = app.page == "video" && app.media.session.revision() == origin;
                    if activate {
                        series.current = Some(index);
                    }
                    let saved = (|| -> Result<()> {
                        if let Some(target) = &target {
                            anyhow::ensure!(
                                clarora_gpui::video_model::install_download_at(
                                    &app.lib, target, &path, None
                                )?,
                                "视频已下载但目标绑定失效，未写回"
                            );
                        }
                        let mut videos = video_library::Collection::load(&app.lib)?;
                        if activate || !videos.cache_series_part(&series, index, &path)? {
                            videos.add_in_group(
                                std::slice::from_ref(&path),
                                Some(&series),
                                &group,
                            )?;
                        }
                        videos.save(&app.lib)?;
                        if !activate
                            && let Some(active) =
                                app.video.series.as_mut().filter(|s| s.base == series.base)
                            && let Some(saved) = videos
                                .items
                                .iter()
                                .filter_map(|video| video.series.as_ref())
                                .find(|s| s.base == active.base)
                        {
                            active.parts.clone_from(&saved.parts);
                        }
                        app.video.collection = videos;
                        Ok(())
                    })();
                    if activate && saved.is_ok() {
                        app.save_video_progress();
                        app.video.series = Some(series);
                        // Opening media reloads subtitles; keep the panel the user is viewing.
                        let panel = app.video.tab;
                        let restore_tab = reading.is_some();
                        if app.open_part_video_at(path, position, from_end, reading, true) {
                            if !restore_tab {
                                app.video.tab = panel;
                            }
                            if app.video.sentence_repeat.is_none() && !from_end {
                                app.media.player.set("pause", "no");
                            }
                            app.report_status(
                                FeedbackKind::Info,
                                if from_end {
                                    format!("正在定位 P{} 的最后一句", index + 1)
                                } else if let Some(total) = app.video.sentence_repeat {
                                    format!(
                                        "正在准备 P{} 的{}播放",
                                        index + 1,
                                        clarora_gpui::video_repeat::label(total)
                                    )
                                } else {
                                    format!("正在播放 P{}", index + 1)
                                },
                            );
                        }
                    } else {
                        app.report_status(
                            FeedbackKind::Info,
                            "分P已下载，返回视频页选集播放".into(),
                        );
                    }
                    if let Err(e) = saved {
                        app.report_status(
                            FeedbackKind::Error,
                            format!("分P已导入，但保存列表失败：{e}"),
                        );
                    }
                }
            }

            Completed::ClipSaved => {
                let start = app.media.session.loop_a;
                app.media.session.loop_a = None;
                app.media.session.loop_b = None;
                if app.media.session.mode == PlaybackMode::Ab {
                    app.media.session.mode = PlaybackMode::Normal;
                }
                if let Some(start) = start {
                    app.media.player.command([
                        "seek".into(),
                        start.to_string(),
                        "absolute+exact".into(),
                    ]);
                }
                app.report_status(FeedbackKind::Info, "片段已存为闪卡，字幕已加下划线".into());
            }

            Completed::VideoTranslated {
                video,
                path,
                source,
                cues,
                favorite_id,
            } if !context.cancelled => {
                let same_source = app.video.cues.len() == source.len()
                    && app
                        .video
                        .cues
                        .iter()
                        .zip(&source)
                        .all(|(a, b)| a.start == b.start && a.end == b.end && a.text == b.text);
                let favorite_matches = favorite_id.is_empty()
                    || app.video.collection.selected.as_deref() == Some(favorite_id.as_str());
                let selected_matches =
                    app.video
                        .collection
                        .selected
                        .as_ref()
                        .is_none_or(|selected| {
                            app.video.collection.items.iter().any(|candidate| {
                                &candidate.id == selected && candidate.contains(&video)
                            })
                        });
                if app.page == "video"
                    && app.media.session.path.as_ref() == Some(&video)
                    && same_source
                    && selected_matches
                    && favorite_matches
                {
                    let ui = app.ui_lang;
                    let status = match cues.iter().find_map(Cue::translation_language) {
                        Some(lang) => {
                            let name = ui.translation_name(lang);
                            match ui {
                                UiLang::Zh => {
                                    format!("{name}字幕已生成并保存，英文和时间轴已保留")
                                }
                                UiLang::Es => format!(
                                    "Se guardaron los subtítulos en {name}. Se conservaron el original en inglés y los tiempos."
                                ),
                            }
                        }
                        None => ui.text(
                            "字幕翻译已保存，英文和时间轴已保留",
                            "Se guardó la traducción. Se conservaron el original en inglés y los tiempos.",
                        ).into(),
                    };
                    app.video.set_cues(cues);
                    app.refresh_saved_ranges();
                    app.video.active = None;
                    app.video.caption_source = VideoCaptionSource::Transcript;
                    app.video.material = None;
                    app.video.material_error.clear();
                    app.media
                        .player
                        .command(["sub-add".into(), path, "select".into()]);
                    app.report_status(FeedbackKind::Info, status);
                } else {
                    app.report_status(
                        FeedbackKind::Info,
                        app.ui_lang.text(
                            "翻译已完成，当前材料已改变，未切换显示",
                            "Se completó la traducción. La vista actual se mantuvo porque cambió el material.",
                        ).into(),
                    );
                }
            }

            _ => app.report_status(FeedbackKind::Info, "已取消".into()),
        }
    }
}

pub(super) fn leave(app: &mut AppView, next: &str) {
    app.video.remove = None;
    if app.page == "video" && next != "video" {
        // Suspend the file-bound request; preserve the page's repeat preference.
        app.reset_video_sentence_request();
    }
}
pub(super) fn enter(app: &mut AppView) {
    if app.page == "video"
        && let Some(path) = app.video.path.clone()
    {
        let trusted = app
            .video
            .collection
            .active()
            .and_then(|video| video.origin.as_ref())
            .is_none_or(|origin| clarora_gpui::video_source::media_matches_origin(&path, origin));
        if trusted {
            app.open_continue(path, false);
        } else {
            app.video.path = None;
            app.report_status(
                FeedbackKind::Error,
                "视频尚未通过来源校验，请重新下载或重新关联该视频".into(),
            );
        }
    }
}

impl AppView {
    fn begin_video_translate(&mut self) -> Result<()> {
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
        let target = match favorite {
            Some(favorite) => {
                clarora_gpui::video_model::target_for_path(&self.lib, &favorite, &video)?
            }
            None => None,
        };
        let ui = self.ui_lang;
        let language =
            ui.translation_name(clarora_gpui::language::TargetLang::from_library(&self.lib));
        let title = match ui {
            UiLang::Zh => format!("生成{language}字幕"),
            UiLang::Es => format!("Generar subtítulos en {language}"),
        };
        self.begin_subtitle(
            &title,
            ui.text("正在准备英文字幕…", "Preparando los subtítulos en inglés…"),
            move |lib, cancel, tx| {
                let progress = |stage: &str| {
                    let _ = tx.send(TaskUpdate::SubtitleProgress(stage.into()));
                };
                let (path, cues) = match target.as_ref() {
                    Some(expected) => video_subtitles::translate_with_progress_for_target(
                        &lib, &video, &source, &cancel, expected, progress,
                    )?,
                    None => video_subtitles::translate_with_progress(
                        &lib, &video, &source, &cancel, progress,
                    )?,
                };
                Ok(Outcome::VideoTranslated {
                    video,
                    path,
                    source,
                    cues,
                    favorite_id,
                })
            },
        );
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
