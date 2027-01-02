//! Audio commands own their action effects and execution.
use super::*;
pub(super) enum Command {
    Audio(String),
    AudioAdjacent(i8),
    AudioPractice(String),
    AudioBlind(bool),
    AudioBlindChinese(bool),
    AudioBlindReveal,
    AudioBlindRevealCue(String, Cue),
    AudioBlindHide,
    AudioBlindResume(bool),
    AudioBlindSentence(i8),
    AudioBlindRow(String, Cue, Option<usize>),
    AudioClipMode,
    AudioClipSelection,
    AudioReview,
    AudioReviewStep(i8),
    AudioReviewStop,
    AudioTools,
    AudioNote,
    AudioNoteSave,
    AudioNotePreview(bool),
    AudioNoteSplit,
    AudioNoteFullscreen,
    AudioNoteFontSize(i8),
    AudioNoteInsertTimestamp,
    AudioNoteInsertCue,
    AudioAnnotate,
    AudioAnnotationView(String, Point<Pixels>),
    AudioAnnotationEdit(String, Option<Point<Pixels>>),
    AudioAnnotationSave,
    AudioAnnotationCancel,
    AudioAnnotationDelete(String),
    AudioAnnotationFlashcard(String),
    AudioAnnotationsCopyMarkdown,
    AudioSceneArtGenerate,
    AudioSceneArtToggle,
    AudioSceneArtCopy,
    AudioSceneArtDelete,
    AudioLayout(crate::app_state::AudioLayout),
    AudioFont(u8),
    AudioCurrent,
    AudioStar(String),
    AudioStarredReview,
    Highlight,
    ClearHighlights,
    AudioFollow,
    AudioCopySubtitle(String, Option<Cue>),
    AudioRepeat(usize),
    AudioRepeatLeadMode(clarora_gpui::video_repeat::RepeatLeadMode),
    AudioSentence(i8),
    Transcribe,
    TranscribeStronger,
    Translate,
    AudioGroupSubtitles(clarora_gpui::audio_batch::Mode),
    AudioSenseGroupsOpen,
    AudioSenseGroupsGenerate(clarora_gpui::audio_sense_groups::Source),
    AudioSenseGroupsCancel(String),
    AudioSenseGroupsStep(i8),
    AudioSenseGroupsExit,
    AudioSenseGroupsSelect(usize),
    AudioSenseGroupsPolicy(clarora_gpui::audio_sense_groups::Policy),
    AudioSenseGroupsRegenerate,
    AudioSenseGroupsDelete,
    AudioSenseGroupsDismissTask,
}
impl Command {
    pub(super) fn effects(&self, app: &AppView) -> Effects {
        Effects {
            restore_focus: (app.page == "listening"
                && matches!(
                    self,
                    Command::Audio(..)
                        | Command::AudioAdjacent(..)
                        | Command::AudioPractice(..)
                        | Command::AudioBlind(..)
                        | Command::AudioRepeat(..)
                        | Command::AudioRepeatLeadMode(..)
                        | Command::AudioSentence(..)
                        | Command::AudioSenseGroupsOpen
                        | Command::AudioSenseGroupsGenerate(..)
                        | Command::AudioSenseGroupsCancel(..)
                        | Command::AudioSenseGroupsStep(..)
                        | Command::AudioSenseGroupsExit
                        | Command::AudioSenseGroupsSelect(..)
                        | Command::AudioSenseGroupsPolicy(..)
                        | Command::AudioSenseGroupsRegenerate
                        | Command::AudioSenseGroupsDelete
                )),
            sync_audio_mode: app.page == "listening"
                && matches!(
                    self,
                    Command::AudioPractice(..)
                        | Command::AudioBlind(..)
                        | Command::AudioBlindRow(..)
                        | Command::AudioClipMode
                        | Command::AudioClipSelection
                ),
            leave_video_sentence: matches!(self, Command::Transcribe | Command::TranscribeStronger),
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
            Command::ClearHighlights => {
                app.audio.key_points.clear();
                app.lib
                    .set_setting(&format!("key_points_{}", app.audio.current_id), "[]")?;
                app.refresh();
            }

            Command::Highlight => {
                ensure!(
                    !(app.page == "listening" && app.audio.blind.enabled),
                    "请先切回字幕模式"
                );
                let audio = app.audio.current_id.clone();
                let cues = app.audio.cues.clone();
                ensure!(
                    !audio.is_empty() && !cues.is_empty(),
                    "请先选择音频并加载字幕"
                );
                app.begin("正在标注学习重点…", move |lib, cancel, _| {
                    Ok(Outcome::KeyPoints(
                        audio,
                        ai::key_points(&lib, &cues, &cancel)?,
                    ))
                });
            }

            Command::Audio(key) => {
                let row = app
                    .audio
                    .audios
                    .iter()
                    .find(|r| text(r, "id") == key)
                    .cloned()
                    .context("音频不存在")?;
                if app.audio.starred_review && !app.audio.library.starred.contains(&key) {
                    app.audio.starred_review = false;
                }
                if app.page == "video" {
                    app.save_media_position();
                }
                app.reset_video_sentence_request();
                app.open_audio(&row);
                app.page = "listening".into();
                app.lib.set_setting("last_page", "listening")?;
                app.refresh_auto_background(cx)?;
            }

            Command::AudioAdjacent(direction) => {
                ensure!(matches!(direction, -1 | 1), "无效的音频切换方向");
                let audios = app.learning_audios();
                let Some(index) = audios
                    .iter()
                    .position(|row| text(row, "id") == app.audio.current_id)
                else {
                    app.report_status(
                        FeedbackKind::Info,
                        if app.audio.current_id.is_empty() {
                            "请先选择音频"
                        } else {
                            "当前音频不在学习队列中"
                        }
                        .into(),
                    );
                    return Ok(());
                };
                let target = index
                    .checked_add_signed(isize::from(direction))
                    .and_then(|index| audios.get(index))
                    .map(|row| (*row).clone());
                let Some(target) = target else {
                    app.report_status(
                        FeedbackKind::Info,
                        if direction > 0 {
                            "已经是最后一条音频"
                        } else {
                            "已经是第一条音频"
                        }
                        .into(),
                    );
                    return Ok(());
                };
                Command::Audio(text(&target, "id")).execute(app, window, cx)?;
            }

            Command::AudioPractice(key) => {
                app.stop_discover_preview();
                let _ = app.exit_audio_sense_groups(false);
                app.reset_audio_sentence_request();
                app.invalidate_blind();
                if app.audio.note_open {
                    let _ = app.save_audio_note_if_dirty(cx);
                }
                app.audio.note_open = false;
                app.audio.starred_review = false;
                ensure!(
                    app.audio.practices.iter().any(|r| text(r, "id") == key),
                    "练习组不存在"
                );
                app.lib.set_setting("library_group", &key)?;
                app.audio.practice_id = key;
                if let Some(row) = app
                    .audio
                    .library
                    .merges
                    .learning(&app.audio.audios, &app.audio.practice_id)
                    .first()
                    .map(|row| (*row).clone())
                {
                    app.open_audio(&row);
                    app.refresh_auto_background(cx)?;
                } else {
                    app.media.player.set("pause", "yes");
                    app.audio.current_id.clear();
                    app.media.release();
                    app.audio.cues.clear();
                    app.audio.scroll.reset(0);
                    app.audio.active = None;
                    app.audio.center.reset();
                    app.audio.waveform = None;
                    app.audio.key_points.clear();
                    if let Some(cancel) = app.audio.waveform_cancel.take() {
                        cancel.store(true, Ordering::SeqCst);
                    }
                    app.audio.waveform_rx = None;
                    app.lib.set_setting("last_listening_audio", "")?;
                    if app.media.session.mode == PlaybackMode::Ab {
                        app.media.session.mode = PlaybackMode::Normal;
                    }
                    app.media.session.loop_a = None;
                    app.media.session.loop_b = None;
                }
            }

            Command::AudioStar(key) => {
                ensure!(
                    app.audio
                        .audios
                        .iter()
                        .any(|r| text(r, "id") == key
                            && text(r, "practice_id") == app.audio.practice_id),
                    "音频不属于当前练习组"
                );
                let starred = app.lib.toggle_audio_star(&key)?;
                if app.audio.starred_review && !starred {
                    app.audio.starred_review = false;
                }
                app.refresh();
                app.report_status(
                    FeedbackKind::Info,
                    if starred {
                        "已加星标，可在“星标”筛选中重点复习".into()
                    } else {
                        "已取消星标".into()
                    },
                );
            }

            Command::AudioStarredReview => {
                if app.audio.starred_review {
                    app.audio.starred_review = false;
                    app.report_status(FeedbackKind::Info, "已退出星标复习".into());
                    return Ok(());
                }
                let first = app
                    .audio
                    .library
                    .merges
                    .learning(&app.audio.audios, &app.audio.practice_id)
                    .into_iter()
                    .find(|r| app.audio.library.starred.contains(&text(r, "id")))
                    .map(|r| text(r, "id"));
                ensure!(
                    first.is_some(),
                    "当前练习组还没有星标音频；先在音频管理里加星标"
                );
                app.audio.starred_review = true;
                app.handle(Action::Audio(first.unwrap()), window, cx);
            }

            Command::AudioBlind(enabled) => {
                app.stop_discover_preview();
                if enabled {
                    if app.sense_active() {
                        app.exit_audio_sense_groups(true)?;
                    }
                    app.stop_audio_review(true);
                }
                app.subtitle_text.borrow_mut().clear();
                ensure!(app.page == "listening", "请先进入音频学习");
                app.audio.blind.enabled = enabled;
                app.invalidate_blind();
                app.assistant_open = false;
                app.output.clear();
                app.chat.reasoning.clear();
                if enabled {
                    // Blind mode must not send or re-add a hidden transcript
                    // captured before the mode switch.
                    app.cancel_chat_task();
                    app.assistant.references.clear();
                    app.assistant.auto_background = false;
                    app.assistant.pending_auto_background = false;
                    app.assistant.pending = None;
                    app.assistant.pending_committed = false;
                    app.assistant.offer = None;
                    app.assistant.draft_initialized = false;
                    app.persist_assistant_references()?;
                    if app.media.session.loop_a.is_none() || app.media.session.loop_b.is_none() {
                        app.media.session.loop_a = None;
                        app.media.session.loop_b = None;
                        if app.media.session.mode == PlaybackMode::Ab {
                            app.media.session.mode = PlaybackMode::Normal;
                        }
                    }
                    app.audio.tools_open = false;
                } else {
                    app.media.player.set("pause", "yes");
                }
                app.sync_chat(window, cx);
                window.focus(&app.focus, cx);
            }

            Command::AudioBlindChinese(enabled) => {
                ensure!(
                    app.page == "listening" && app.audio.blind.enabled,
                    "请先开启盲听"
                );
                app.lib
                    .set_setting("blind_chinese_hint", if enabled { "true" } else { "false" })?;
                app.audio.blind_chinese = enabled;
                app.invalidate_blind();
                app.assistant_open = false;
                app.sync_chat(window, cx);
                window.focus(&app.focus, cx);
            }

            action @ (Command::AudioBlindReveal | Command::AudioBlindRevealCue(..)) => {
                ensure!(
                    app.page == "listening" && app.audio.blind.enabled,
                    "请先开启盲听"
                );
                ensure!(
                    app.audio.blind_pending.is_none(),
                    "正在确认上一条字幕，请稍候"
                );
                ensure!(
                    app.audio
                        .blind_settle_until
                        .is_none_or(|t| Instant::now() >= t),
                    "正在定位，请稍候重试"
                );
                let playback = app.media.player.snapshot();
                ensure!(
                    !app.audio.current_id.is_empty()
                        && app
                            .media
                            .session
                            .path
                            .as_ref()
                            .is_some_and(|p| p.to_string_lossy() == playback.path),
                    "音频正在切换，请稍候"
                );
                let target = if let Command::AudioBlindRevealCue(audio_id, cue) = action {
                    ensure!(audio_id == app.audio.current_id, "音频已切换，请重新选择");
                    blind_listening::row_target(&app.audio.cues, &cue, playback.duration)
                        .context("字幕已变化或时间无效，请重新选择")?;
                    blind_listening::Revealed { cue, sparse: false }
                } else {
                    blind_listening::resolve(&app.audio.cues, playback.position, playback.duration)
                        .context("播放到有字幕的部分后再查看")?
                };
                app.invalidate_blind();
                app.assistant_open = false;
                app.sync_chat(window, cx);
                app.audio.blind_pending =
                    Some((Instant::now(), app.audio.current_id.clone(), target));
                app.media.player.set("pause", "yes");
                app.report_status(
                    FeedbackKind::Progress,
                    "正在暂停，确认后显示所选字幕…".into(),
                );
            }

            Command::AudioBlindHide => {
                app.invalidate_blind();
                app.sync_chat(window, cx);
                window.focus(&app.focus, cx);
            }

            Command::AudioBlindResume(restart) => {
                ensure!(
                    app.page == "listening"
                        && app.audio.blind.enabled
                        && !app.audio.current_id.is_empty(),
                    "请先选择音频并开启盲听"
                );
                app.invalidate_blind();
                app.assistant_open = false;
                if restart {
                    app.media.player.command(["seek", "0", "absolute+exact"]);
                }
                app.media.player.set("pause", "no");
                app.audio.blind_settle_until = Some(Instant::now() + Duration::from_millis(200));
                app.sync_chat(window, cx);
                window.focus(&app.focus, cx);
            }

            Command::AudioBlindRow(audio_id, cue, word_index) => {
                ensure!(
                    app.page == "listening" && app.audio.blind.enabled,
                    "请先开启盲听"
                );
                let playback = app.media.player.snapshot();
                ensure!(
                    audio_id == app.audio.current_id
                        && !audio_id.is_empty()
                        && app
                            .media
                            .session
                            .path
                            .as_ref()
                            .is_some_and(|p| p.to_string_lossy() == playback.path),
                    "音频正在切换，请重试"
                );
                let start = match word_index {
                    Some(index) => blind_listening::word_target(
                        &app.audio.cues,
                        &cue,
                        index,
                        playback.duration,
                    ),
                    None => blind_listening::row_target(&app.audio.cues, &cue, playback.duration),
                }
                .context("字幕已变化或时间无效，请重新选择")?;
                app.invalidate_blind();
                app.assistant_open = false;
                if app.seek_audio_repeat(start, true)? {
                    app.sync_chat(window, cx);
                    window.focus(&app.focus, cx);
                    return Ok(());
                }
                let outside_loop = app.media.session.mode == PlaybackMode::Ab
                    && app
                        .media
                        .session
                        .loop_a
                        .zip(app.media.session.loop_b)
                        .is_some_and(|(a, b)| start < a || start >= b);
                if outside_loop {
                    app.media.session.mode = PlaybackMode::Normal;
                    app.media.session.loop_a = None;
                    app.media.session.loop_b = None;
                }
                app.media.player.command([
                    "seek".into(),
                    start.to_string(),
                    "absolute+exact".into(),
                ]);
                app.media.player.set("pause", "no");
                app.audio.blind_settle_until = Some(Instant::now() + Duration::from_millis(250));
                if outside_loop {
                    app.report_status(FeedbackKind::Info, "已退出 A–B 循环".into());
                }
                app.sync_chat(window, cx);
                window.focus(&app.focus, cx);
            }

            Command::AudioBlindSentence(direction) => {
                if app.audio.repeat_mode.is_sentence() {
                    app.audio_sentence(direction)?;
                    return Ok(());
                }
                ensure!(
                    app.page == "listening" && app.audio.blind.enabled,
                    "请先开启盲听"
                );
                ensure!(
                    app.audio.blind_pending.is_none(),
                    "正在确认上一条字幕，请稍候"
                );
                ensure!(
                    app.audio
                        .blind_settle_until
                        .is_none_or(|t| Instant::now() >= t),
                    "正在定位，请稍候重试"
                );
                let playback = app.media.player.snapshot();
                ensure!(
                    !app.audio.current_id.is_empty()
                        && app
                            .media
                            .session
                            .path
                            .as_ref()
                            .is_some_and(|p| p.to_string_lossy() == playback.path),
                    "音频正在切换，请稍候"
                );
                let target = blind_listening::sentence_target(
                    &app.audio.cues,
                    playback.position,
                    playback.duration,
                    app.audio.blind.revealed.as_ref(),
                    direction,
                    app.media
                        .session
                        .loop_a
                        .zip(app.media.session.loop_b)
                        .filter(|(a, b)| app.media.session.mode == PlaybackMode::Ab && b > a),
                )
                .context("当前范围内没有可播放的字幕句")?;
                app.invalidate_blind();
                app.assistant_open = false;
                app.media.player.command([
                    "seek".into(),
                    target.cue.start.to_string(),
                    "absolute+exact".into(),
                ]);
                app.media.player.set("pause", "no");
                app.audio.blind_settle_until = Some(Instant::now() + Duration::from_millis(250));
                app.sync_chat(window, cx);
                window.focus(&app.focus, cx);
            }

            Command::AudioClipMode => {
                ensure!(!app.audio.blind.enabled, "请先切回字幕模式");
                if app.sense_active() {
                    app.exit_audio_sense_groups(true)?;
                }
                app.stop_audio_review(true);
                let entering = !app.audio.clip_mode;
                if entering {
                    app.remember_audio_repeat_before_clip();
                }
                app.audio.clip_mode = entering;
                app.learning_skills.open_word_popover = None;
                if app.audio.clip_mode {
                    if let Some((a, b)) = app.clip_range() {
                        let has_range = app
                            .media
                            .session
                            .loop_a
                            .zip(app.media.session.loop_b)
                            .is_some_and(|(a, b)| b > a);
                        if !has_range {
                            let paused = app.media.snapshot.paused;
                            app.media.session.loop_a = Some(a);
                            app.media.session.loop_b = Some(b);
                            app.media.session.mode = PlaybackMode::Ab;
                            let (front, back) = subtitles::excerpt(&app.audio.cues, a, b);
                            app.set_audio_clip_draft(a, b, front, back, window, cx);
                            app.media.player.command([
                                "seek".into(),
                                a.to_string(),
                                "absolute+exact".into(),
                            ]);
                            if paused {
                                app.media.player.set("pause", "yes");
                            }
                            app.report_status(
                                FeedbackKind::Info,
                                "已按当前句设置 A–B，可拖动波形边界调整".into(),
                            );
                        }
                    }
                } else {
                    app.media.session.loop_a = None;
                    app.media.session.loop_b = None;
                    app.restore_audio_repeat_after_clip(None);
                    app.clear_audio_clip_draft(window, cx);
                }
            }

            Command::AudioClipSelection => {
                ensure!(app.page == "listening", "请先进入音频学习");
                ensure!(!app.audio.blind.enabled, "请先切回字幕模式");
                ensure!(
                    app.media.session.is_audio(&app.audio.current_id),
                    "当前播放器不是所选音频"
                );
                let (a, b) = app
                    .subtitle_text
                    .borrow()
                    .selection_clip_range(&app.audio.cues)
                    .context("请先拖选英文字幕")?;
                ensure!(b > a, "所选字幕没有有效的片段范围");
                if app.sense_active() {
                    app.exit_audio_sense_groups(true)?;
                }
                app.stop_audio_review(true);
                app.remember_audio_repeat_before_clip();
                app.audio.clip_mode = true;
                app.learning_skills.open_word_popover = None;
                let paused = app.media.snapshot.paused;
                app.media.session.loop_a = Some(a);
                app.media.session.loop_b = Some(b);
                app.media.session.mode = PlaybackMode::Ab;
                let (front, back) = subtitles::excerpt(&app.audio.cues, a, b);
                app.set_audio_clip_draft(a, b, front, back, window, cx);
                app.media
                    .player
                    .command(["seek".into(), a.to_string(), "absolute+exact".into()]);
                if paused {
                    app.media.player.set("pause", "yes");
                }
                app.subtitle_text.borrow_mut().clear();
                app.assistant.offer = None;
                app.report_status(
                    FeedbackKind::Info,
                    "已按所选字幕设置 A–B，可拖动波形边界调整".into(),
                );
            }

            Command::AudioReview => {
                app.stop_discover_preview();
                ensure!(app.page == "listening", "请先进入音频学习");
                if app.sense_active() {
                    app.exit_audio_sense_groups(true)?;
                }
                app.start_audio_review()?;
            }

            Command::AudioReviewStep(direction) => {
                ensure!(app.page == "listening", "请先进入音频学习");
                if app.sense_active() {
                    app.exit_audio_sense_groups(true)?;
                }
                app.step_audio_review(direction)?;
            }

            Command::AudioReviewStop => app.stop_audio_review(true),

            Command::AudioTools => {
                ensure!(!app.audio.blind.enabled, "请先切回字幕模式");
                app.audio.tools_open = !app.audio.tools_open;
            }

            Command::AudioNote => {
                ensure!(!app.audio.current_id.is_empty(), "请先选择音频");
                if app.audio.note_open {
                    let _ = app.save_audio_note_if_dirty(cx);
                    app.audio.note_open = false;
                    app.audio.note_fullscreen = false;
                    app.audio.note_split = false;
                } else {
                    let note = app.current_audio_saved_note();
                    let has_note = !note.trim().is_empty();
                    app.set(crate::InputKey::AudioNote, note, window, cx);
                    app.audio.note_preview = has_note;
                    app.audio.note_split = false;
                    app.audio.note_open = true;
                }
            }

            Command::AudioNoteSave => {
                ensure!(!app.audio.current_id.is_empty(), "请先选择音频");
                let note = app.value(crate::InputKey::AudioNote, cx);
                app.lib.set_audio_note(&app.audio.current_id, &note)?;
                app.sync_saved_audio_note(&app.audio.current_id.clone(), &note);
                app.report_status(FeedbackKind::Info, "音频笔记已保存".into());
            }

            Command::AudioNotePreview(preview) => {
                ensure!(!app.audio.current_id.is_empty(), "请先选择音频");
                if preview {
                    let _ = app.save_audio_note_if_dirty(cx);
                }
                app.audio.note_preview = preview;
                app.audio.note_split = false;
            }

            Command::AudioNoteSplit => {
                ensure!(!app.audio.current_id.is_empty(), "请先选择音频");
                app.audio.note_preview = false;
                app.audio.note_split = true;
            }

            Command::AudioNoteFullscreen => {
                ensure!(app.audio.note_open, "请先打开音频笔记");
                let entering = !app.audio.note_fullscreen;
                app.audio.note_fullscreen = entering;
                if entering
                    && !app.audio.note_preview
                    && f32::from(window.viewport_size().width) >= 760.
                {
                    app.audio.note_split = true;
                }
            }

            Command::AudioNoteFontSize(delta) => {
                let next =
                    (i16::from(app.audio.note_font_size) + i16::from(delta)).clamp(14, 24) as u8;
                app.audio.note_font_size = next;
                let _ = app
                    .lib
                    .set_setting("audio_note_font_size", &next.to_string());
            }

            Command::AudioNoteInsertTimestamp => {
                ensure!(!app.audio.current_id.is_empty(), "请先选择音频");
                let pos = app.media.snapshot.position.max(0.);
                let stamp = format!("[{:02}:{:02}] ", (pos as u64) / 60, (pos as u64) % 60);
                app.append_audio_note_snippet(&stamp, window, cx);
            }

            Command::AudioNoteInsertCue => {
                ensure!(!app.audio.current_id.is_empty(), "请先选择音频");
                let cue = app
                    .audio
                    .cues
                    .iter()
                    .find(|c| {
                        app.media.snapshot.position >= c.start
                            && app.media.snapshot.position <= c.end
                    })
                    .or_else(|| {
                        app.audio
                            .cues
                            .iter()
                            .rev()
                            .find(|c| c.start <= app.media.snapshot.position)
                    })
                    .context("当前位置没有可插入的字幕句")?;
                let (orig, _) = subtitles::languages(std::slice::from_ref(cue));
                let text = orig.trim();
                ensure!(!text.is_empty(), "当前字幕句为空");
                let t = cue.start.max(0.) as u64;
                let snippet = format!("- [{:02}:{:02}] {text}\n", t / 60, t % 60);
                app.append_audio_note_snippet(&snippet, window, cx);
            }

            Command::AudioAnnotate => {
                ensure!(
                    app.page == "listening" && !app.audio.blind.enabled,
                    "请先进入音频学习并显示字幕"
                );
                let anchor = app
                    .selected_annotation_anchor()
                    .context("请先在字幕中拖选要批注的词或短语")?;
                let position = app
                    .assistant
                    .offer
                    .as_ref()
                    .map(|(_, position)| *position)
                    .or(app.assistant.last_press);
                app.start_annotation_editor(None, anchor, position, window, cx);
            }

            Command::AudioAnnotationView(id, position) => {
                ensure!(app.page == "listening", "请先进入音频学习");
                ensure!(app.annotation(&id).is_some(), "批注已不存在");
                app.audio.annotation_editor = None;
                app.audio.annotation_bubble = Some((id, position));
            }

            Command::AudioAnnotationEdit(id, position) => {
                let annotation = app.annotation(&id).context("批注已不存在")?;
                app.start_annotation_editor(
                    Some(&annotation.id),
                    annotation.anchor(),
                    position,
                    window,
                    cx,
                );
            }

            Command::AudioAnnotationSave => {
                ensure!(app.audio.annotation_editor.is_some(), "批注输入框未打开");
                let note = app.value(crate::InputKey::AudioAnnotation, cx);
                ensure!(!note.trim().is_empty(), "批注内容不能为空");
                ensure!(!app.audio.current_id.is_empty(), "请先选择音频");
                // Keep the editor on screen until the write succeeds so a
                // validation or database error never discards the typed note.
                {
                    let editor = app
                        .audio
                        .annotation_editor
                        .as_ref()
                        .context("批注输入框未打开")?;
                    let mut annotation = editor
                        .id
                        .as_deref()
                        .and_then(|id| app.annotation(id))
                        .unwrap_or_else(|| {
                            clarora_gpui::annotations::Annotation::new(
                                clarora_gpui::annotations::AUDIO,
                                &app.audio.current_id,
                                &editor.anchor,
                                "",
                            )
                        });
                    ensure!(
                        annotation.target_id == app.audio.current_id,
                        "音频已切换，请重新批注"
                    );
                    annotation.start = editor.anchor.start;
                    annotation.end = editor.anchor.end;
                    annotation.quote = editor.anchor.quote.trim().into();
                    annotation.cue_text = editor.anchor.cue_text.trim().into();
                    annotation.note = note.trim().into();
                    annotation.updated_at = clarora_gpui::data::now();
                    clarora_gpui::annotations::save(&app.lib, &annotation)?;
                }
                app.audio.annotation_editor = None;
                app.reload_annotations();
                let audio_id = app.audio.current_id.clone();
                app.invalidate_card_notes_for_media(clarora_gpui::annotations::AUDIO, &audio_id);
                app.subtitle_text.borrow_mut().clear();
                app.report_status(FeedbackKind::Info, "批注已保存".into());
            }

            Command::AudioAnnotationCancel => {
                app.audio.annotation_editor = None;
                app.audio.annotation_bubble = None;
                app.subtitle_text.borrow_mut().clear();
            }

            Command::AudioAnnotationDelete(id) => {
                clarora_gpui::annotations::delete(&app.lib, &id)?;
                if app
                    .audio
                    .annotation_editor
                    .as_ref()
                    .and_then(|e| e.id.as_deref())
                    == Some(id.as_str())
                {
                    app.audio.annotation_editor = None;
                }
                if app
                    .audio
                    .annotation_bubble
                    .as_ref()
                    .map(|(key, _)| key.as_str())
                    == Some(id.as_str())
                {
                    app.audio.annotation_bubble = None;
                }
                app.reload_annotations();
                let audio_id = app.audio.current_id.clone();
                app.invalidate_card_notes_for_media(clarora_gpui::annotations::AUDIO, &audio_id);
                app.report_status(FeedbackKind::Info, "批注已删除".into());
            }

            Command::AudioAnnotationFlashcard(id) => {
                let annotation = app.annotation(&id).context("批注已不存在")?;
                clarora_gpui::annotations::to_flashcard(&app.lib, &annotation)?;
                app.audio.annotation_cards.insert(id);
                app.report_status(FeedbackKind::Info, "已从批注创建闪卡".into());
            }

            Command::AudioAnnotationsCopyMarkdown => {
                ensure!(app.page == "listening", "请先进入音频学习");
                let summary = if app.audio.note_open {
                    app.value(crate::InputKey::AudioNote, cx)
                } else {
                    app.audio
                        .audios
                        .iter()
                        .find(|row| text(row, "id") == app.audio.current_id)
                        .map(|row| text(row, "note"))
                        .unwrap_or_default()
                };
                let body = clarora_gpui::annotations::markdown_with_cards(
                    &summary,
                    &app.audio.annotations,
                    &app.audio.linked_card_notes,
                    app.ui_lang,
                );
                cx.write_to_clipboard(ClipboardItem::new_string(body));
                app.report_status(FeedbackKind::Info, "已复制笔记与批注 Markdown".into());
            }

            Command::AudioSceneArtGenerate => {
                ensure!(!app.audio.current_id.is_empty(), "请先选择音频");
                let audio_id = app.audio.current_id.clone();
                let title = app
                    .audio
                    .audios
                    .iter()
                    .find(|row| text(row, "id") == audio_id)
                    .map(|row| text(row, "name"))
                    .unwrap_or_default();
                let cues = app.audio.cues.clone();
                app.begin(
                    "正在根据主题生成像素 SVG 记忆图…",
                    move |lib, cancel, _| {
                        let art = clarora_gpui::audio_scene_art::generate(
                            &lib, &audio_id, &title, &cues, &cancel,
                        )?;
                        clarora_gpui::audio_scene_art::save(&lib, &art)?;
                        Ok(Outcome::AudioSceneArt(Box::new(art)))
                    },
                );
            }

            Command::AudioSceneArtToggle => {
                ensure!(!app.audio.current_id.is_empty(), "请先选择音频");
                if app.audio.scene_art.is_none() {
                    app.handle(Action::AudioSceneArtGenerate, window, cx);
                } else {
                    app.audio.scene_art_open = !app.audio.scene_art_open;
                }
            }

            Command::AudioSceneArtCopy => {
                if let Some((art, _)) = &app.audio.scene_art {
                    cx.write_to_clipboard(ClipboardItem::new_string(art.svg.clone()));
                    app.report_status(FeedbackKind::Info, "已复制主题像素 SVG 代码".into());
                }
            }

            Command::AudioSceneArtDelete => {
                ensure!(!app.audio.current_id.is_empty(), "请先选择音频");
                clarora_gpui::audio_scene_art::delete(&app.lib, &app.audio.current_id)?;
                app.audio.scene_art = None;
                app.report_status(FeedbackKind::Info, "已移除当前音频的主题像素图".into());
            }

            Command::AudioCurrent => app.audio.show_current = !app.audio.show_current,

            Command::AudioFollow => {
                if app.audio_preview_active() {
                    app.audio.discover.preview_follow = !app.audio.discover.preview_follow;
                    if app.audio.discover.preview_follow
                        && let Some(i) = app.audio.discover.preview_active_cue
                    {
                        app.audio.discover.preview_center.request(i);
                    }
                } else {
                    app.audio.follow = !app.audio.follow;
                    if app.audio.follow {
                        app.subtitle_text.borrow_mut().clear();
                        app.assistant.offer = None;
                        if let Some(i) = app.audio.active {
                            app.audio.center.request(i);
                        }
                    }
                }
            }

            Command::AudioLayout(layout) => {
                app.lib.set_setting(
                    "audio_subtitle_layout",
                    match layout {
                        crate::app_state::AudioLayout::Reading => "reading",
                        crate::app_state::AudioLayout::Immersive => "immersive",
                    },
                )?;
                app.audio.layout = layout;
                let top = app.audio.scroll.logical_scroll_top();
                app.audio.scroll.reset(app.audio.cues.len());
                app.audio.scroll.scroll_to(top);
                if app.audio.follow
                    && let Some(i) = app.audio.active
                {
                    app.audio.center.request(i);
                }
            }
            Command::AudioFont(size) => {
                ensure!([14, 16, 18, 20, 24, 28, 32].contains(&size), "无效字幕字号");
                app.audio.font_size = size;
                app.lib
                    .set_setting("subtitle_font_size", &size.to_string())?;
                app.invalidate_blind();
                app.audio.scroll.reset(app.audio.cues.len());
                if let Some(index) = app.audio.active {
                    app.audio.center.request(index);
                }
            }

            Command::AudioRepeat(mode) => app.set_audio_repeat_mode(mode)?,

            Command::AudioRepeatLeadMode(mode) => app.set_audio_repeat_lead_mode(mode)?,

            Command::AudioSentence(direction) => app.audio_sentence(direction)?,

            Command::AudioCopySubtitle(audio_id, cue) => {
                ensure!(
                    app.page == "listening"
                        && !audio_id.is_empty()
                        && audio_id == app.audio.current_id,
                    "音频已切换，请重新复制"
                );
                let body = blind_listening::copy_text(
                    &app.audio.cues,
                    cue.as_ref(),
                    &app.audio.blind,
                    app.audio.blind_chinese,
                )
                .context("暂无可复制的字幕；盲听时请先翻开对应句子")?;
                cx.write_to_clipboard(ClipboardItem::new_string(body));
                if cue.is_some() {
                    app.report_status(FeedbackKind::Info, "已复制这句字幕".into());
                } else {
                    app.audio.copied_at =
                        Some((app.audio.current_id.clone(), std::time::Instant::now()));
                    cx.spawn(async move |view, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(1600))
                            .await;
                        let _ = view.update(cx, |_, cx| cx.notify());
                    })
                    .detach();
                }
            }

            Command::Transcribe => {
                let mode = clarora_gpui::audio_batch::Mode::English;
                let row = app.selected().context("请先选择音频")?;
                let target = audio_subtitles_controller::Target {
                    audio: Some(text(&row, "id")),
                    name: text(&row, "name"),
                    mode,
                };
                app.begin_audio_subtitles(
                    clarora_gpui::audio_batch::Plan::single(row, mode)?,
                    target,
                )?;
            }

            Command::TranscribeStronger => {
                let mode = clarora_gpui::audio_batch::Mode::English;
                let row = app.selected().context("请先选择音频")?;
                let (model, _) = app
                    .stronger_local_model()
                    .context("没有已下载的更高精度同语言本机转写模型；请先在设置 → 语音模型下载")?;
                let target = audio_subtitles_controller::Target {
                    audio: Some(text(&row, "id")),
                    name: text(&row, "name"),
                    mode,
                };
                let mut plan = clarora_gpui::audio_batch::Plan::single(row, mode)?;
                plan.model = Some(model.id.into());
                app.begin_audio_subtitles(plan, target)?;
            }

            Command::Translate => {
                let target = clarora_gpui::language::TargetLang::from_library(&app.lib);
                if subtitles::has_translation(&app.audio.cues, target) {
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
                                    if let Err(error) = this.begin_audio_translate() {
                                        this.report_status(
                                            FeedbackKind::Error,
                                            format!("重新翻译失败：{error:#}"),
                                        );
                                    }
                                    cx.notify();
                                });
                                true
                            })
                    });
                    return Ok(());
                }
                app.begin_audio_translate()?;
            }

            Command::AudioGroupSubtitles(mode) => {
                ensure!(
                    !app.tasks.audio_subtitles.lane.is_running(),
                    "已有音频字幕任务正在处理，请完成或取消后重试"
                );
                let plan =
                    clarora_gpui::audio_batch::Plan::new(&app.lib, &app.audio.practice_id, mode)?;
                let target = audio_subtitles_controller::Target {
                    audio: None,
                    name: plan.group_name.clone(),
                    mode,
                };
                app.begin_audio_subtitles(plan, target)?;
            }
            Command::AudioSenseGroupsOpen => {
                app.stop_discover_preview();
                app.open_audio_sense_groups_entry(window, cx)?;
            }
            Command::AudioSenseGroupsGenerate(source) => {
                app.start_audio_sense_groups_generation(source, window, cx)?;
            }
            Command::AudioSenseGroupsCancel(token) => {
                app.cancel_audio_sense_groups(&token);
            }
            Command::AudioSenseGroupsStep(direction) => {
                if app.sense_active() {
                    app.step_audio_sense_group(direction)?;
                }
            }
            Command::AudioSenseGroupsExit => {
                app.exit_audio_sense_groups(true)?;
            }
            Command::AudioSenseGroupsSelect(index) => {
                app.select_audio_sense_group(index)?;
            }
            Command::AudioSenseGroupsPolicy(policy) => {
                app.set_audio_sense_group_policy(policy)?;
            }
            Command::AudioSenseGroupsRegenerate => {
                app.regenerate_audio_sense_groups(window, cx)?;
            }
            Command::AudioSenseGroupsDelete => {
                app.open_audio_sense_groups_delete_dialog(window, cx)?;
            }
            Command::AudioSenseGroupsDismissTask => {
                app.dismiss_audio_sense_groups_notice();
            }
        }
        Ok(())
    }
}

impl AppView {
    fn begin_audio_translate(&mut self) -> Result<()> {
        let row = self.selected().context("请先选择音频")?;
        ensure!(!self.audio.cues.is_empty(), "请先导入或生成原文字幕");
        let mode = clarora_gpui::audio_batch::Mode::Chinese;
        let target = audio_subtitles_controller::Target {
            audio: Some(text(&row, "id")),
            name: text(&row, "name"),
            mode,
        };
        let lang = clarora_gpui::language::TargetLang::from_library(&self.lib);
        let plan = if subtitles::has_translation(&self.audio.cues, lang) {
            clarora_gpui::audio_batch::Plan::single_retranslate(row)?
        } else {
            clarora_gpui::audio_batch::Plan::single(row, mode)?
        };
        self.begin_audio_subtitles(plan, target)
    }
}

// Completion policy belongs to this domain: cancellation may race a durable commit.
pub(super) enum Completed {
    ClipSaved(crate::task_controller::ClipExportState),
    KeyPoints(String, Vec<ai::KeyPoint>),
    TtsReady(Row),
    AudioMerged(clarora_gpui::audio_tools::Merged),
    AudioMergeRecomposed(clarora_gpui::audio_tools::RecomposeOutcome),
    AudioDirectoryImported(clarora_gpui::data::AudioDirectoryImport),
    PodcastEpisodeImported(clarora_gpui::audio_discover::ImportedEpisode),
    AudioSceneArt(Box<clarora_gpui::audio_scene_art::SceneArt>),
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
            Completed::AudioDirectoryImported(report) => {
                // The worker may have queued a complete report just before the
                // user cancels; the lane still records that request.
                if report.cancelled || context.cancelled {
                    app.refresh_view_data();
                    let mut message = format!(
                        "已取消导入「{}」；本次已写入 {} 条音频",
                        report.name, report.imported
                    );
                    if !report.errors.is_empty() {
                        let shown = report
                            .errors
                            .iter()
                            .take(4)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join("；");
                        message.push_str(&format!("；{} 条失败：{shown}", report.errors.len()));
                        if report.errors.len() > 4 {
                            message.push('…');
                        }
                    }
                    app.report_status(
                        if report.errors.is_empty() {
                            FeedbackKind::Info
                        } else {
                            FeedbackKind::Error
                        },
                        message,
                    );
                    return;
                }
                let imported_group = report.group.clone();
                let imported_count = report.imported;
                app.audio.practice_id = report.group;
                let _ = app.lib.set_setting("library_group", &app.audio.practice_id);
                app.audio.library.cancel_rename();
                app.audio.checked.clear();
                app.audio.library.selected.clear();
                app.audio.library.filter = 0;
                app.audio.library.tool.clear();
                app.audio.library.pending_delete.clear();
                app.audio.library.short_merge = None;
                app.set(crate::InputKey::LibrarySearch, "", window, cx);
                app.refresh_view_data();
                if imported_count >= 2 {
                    app.start_short_merge_scan(&imported_group, false);
                }
                let mut message = format!(
                    "已从文件夹导入 {} 条音频到「{}」",
                    report.imported, report.name
                );
                if report.errors.is_empty() {
                    app.report_status(FeedbackKind::Info, message);
                } else {
                    let shown = report
                        .errors
                        .iter()
                        .take(4)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("；");
                    message.push_str(&format!("；{} 条失败：{shown}", report.errors.len()));
                    if report.errors.len() > 4 {
                        message.push('…');
                    }
                    app.report_status(FeedbackKind::Error, message);
                }
            }
            Completed::PodcastEpisodeImported(imported) => {
                if context.cancelled {
                    app.refresh_view_data();
                    app.report_status(FeedbackKind::Info, "已取消下载播客单集".into());
                    return;
                }
                app.audio.practice_id = imported.group_id.clone();
                let _ = app.lib.set_setting("library_group", &app.audio.practice_id);
                app.audio.library.selected = imported.audio_id.clone();
                app.audio
                    .discover
                    .imported_urls
                    .insert(imported.audio_url.clone());
                app.audio.discover.last_imported_audio =
                    Some((imported.group_id.clone(), imported.audio_id.clone()));
                app.refresh_view_data();
                let mut msg = format!(
                    "已导入「{}」到练习组「{}」",
                    imported.audio_name, imported.group_name
                );
                if imported.subtitle_imported {
                    msg.push_str("（已自动导入官方字幕）");
                } else if let Some(note) = imported.subtitle_note {
                    msg.push_str(&format!("（{note}）"));
                }
                app.report_status(FeedbackKind::Info, msg);
            }

            Completed::ClipSaved(export) => {
                if app.page != "listening"
                    || export != crate::task_controller::ClipExportState::capture(app, cx)
                {
                    app.report_status(FeedbackKind::Info, "片段已存为闪卡".into());
                    return;
                }
                let start = app.media.session.loop_a;
                app.audio.clip_mode = false;
                app.media.session.loop_a = None;
                app.media.session.loop_b = None;
                app.clear_audio_clip_draft(window, cx);
                app.restore_audio_repeat_after_clip(start);
                app.report_status(FeedbackKind::Info, "片段已存为闪卡，已退出 A-B 精听".into());
            }
            Completed::AudioMerged(merged) => {
                context.cancelled = false;
                if app.audio.practice_id == text(&merged.row, "practice_id") {
                    app.audio.library.selected = text(&merged.row, "id");
                    app.audio.checked.clear();
                    app.audio.library.batch = false;
                    app.audio.library.filter = 0;
                    app.audio.library.show_sources = false;
                    app.audio.library.short_merge = None;
                    if app.audio.library.tool == "merge-suggest" {
                        app.audio.library.tool.clear();
                    }
                    app.set(crate::InputKey::LibrarySearch, "", window, cx);
                    if app.page == "listening" {
                        app.open_audio(&merged.row);
                        app.media.player.set("pause", "yes");
                    }
                }
                app.report_status(
                    FeedbackKind::Info,
                    format!(
                        "已合并 {} 条音频。原音频和字幕保留，学习时使用合并版本。{}",
                        merged.sources,
                        if merged.subtitles_complete {
                            "字幕已按合并顺序衔接。"
                        } else {
                            "部分原音频缺少字幕，请为合并版本生成完整字幕。"
                        }
                    ),
                );
            }

            Completed::AudioMergeRecomposed(outcome) => {
                context.cancelled = false;
                let keep_panel_open = app.audio.library.tool == "merge-manage";
                app.stop_merge_member_preview();
                app.audio.merge_manage_scan = None;
                app.audio.library.merge_manage = None;
                match outcome {
                    clarora_gpui::audio_tools::RecomposeOutcome::Rebuilt {
                        merged,
                        removed_count,
                        deleted_count,
                    } => {
                        let new_id = text(&merged.row, "id");
                        let new_name = text(&merged.row, "name");
                        let practice_id = text(&merged.row, "practice_id");
                        if app.audio.practice_id == practice_id {
                            app.audio.library.selected = new_id.clone();
                        }
                        app.refresh();
                        if keep_panel_open && app.audio.practice_id == practice_id {
                            app.audio.library.tool = "merge-manage".into();
                            app.start_merge_manage_scan(&new_id, &new_name, &practice_id, None);
                        } else if app.audio.library.tool == "merge-manage" {
                            app.audio.library.tool.clear();
                        }
                        app.report_status(
                            FeedbackKind::Info,
                            format!(
                                "已重新合并剩余 {} 条音频（移出 {} 条、彻底删除 {} 条）。{}",
                                merged.sources,
                                removed_count,
                                deleted_count,
                                if merged.subtitles_complete {
                                    "字幕已同步更新。"
                                } else {
                                    "部分音频缺少字幕。"
                                }
                            ),
                        );
                    }
                    clarora_gpui::audio_tools::RecomposeOutcome::Dissolved {
                        practice_id,
                        remaining_id,
                        removed_count,
                        deleted_count,
                    } => {
                        if app.audio.library.tool == "merge-manage" {
                            app.audio.library.tool.clear();
                        }
                        if app.audio.practice_id == practice_id {
                            app.audio.library.selected = remaining_id.unwrap_or_default();
                        }
                        app.audio.current_id.clear();
                        app.refresh();
                        app.report_status(
                            FeedbackKind::Info,
                            format!(
                                "剩余不足 2 条，已解散合并（移出 {} 条、彻底删除 {} 条）。",
                                removed_count, deleted_count
                            ),
                        );
                    }
                }
            }

            Completed::TtsReady(row) => {
                app.report_status(
                    FeedbackKind::Info,
                    "音频及逐句字幕已保存到生成时选择的练习组，点击试听查看".into(),
                );
                if text(&row, "practice_id") == app.audio.practice_id {
                    app.audio.library.selected = text(&row, "id");
                }
                app.tts.last = Some(row);
            }

            Completed::KeyPoints(audio, points) if !context.cancelled => {
                let _ = app.lib.set_setting(
                    &format!("key_points_{audio}"),
                    &serde_json::to_string(&points).unwrap_or_default(),
                );
                if app.audio.current_id == audio {
                    app.audio.key_points = points;
                }
                app.report_status(FeedbackKind::Info, "学习重点已标注，可悬停查看释义".into());
            }

            Completed::AudioSceneArt(art) if !context.cancelled => {
                if app.audio.current_id == art.audio_id
                    && let Ok(parsed) =
                        clarora_gpui::audio_scene_art::parse_safe_pixel_svg(&art.svg)
                {
                    app.audio.scene_art_audio_id = art.audio_id.clone();
                    app.audio.scene_art = Some((*art, parsed));
                    app.audio.scene_art_open = true;
                }
                app.report_status(FeedbackKind::Info, "主题像素记忆图已生成".into());
            }

            _ => app.report_status(FeedbackKind::Info, "已取消".into()),
        }
    }
}

pub(super) fn prepare_leave(app: &mut AppView) {
    app.audio.blind.enabled = false;
    app.invalidate_blind();
}
pub(super) fn leave(app: &mut AppView, next: &str) {
    if app.page == "listening" && next != "listening" {
        app.stop_discover_preview();
        app.audio.discover.open = false;
        let _ = app.exit_audio_sense_groups(false);
        app.audio.starred_review = false;
        app.reset_audio_sentence_request();
        if app.media.session.mode.is_sentence() {
            app.media.session.mode = PlaybackMode::Normal;
        }
    }
}
pub(super) fn enter(app: &mut AppView) {
    if app.page == "listening" {
        app.restore_listening();
    }
}
