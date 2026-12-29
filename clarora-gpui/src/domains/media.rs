//! Media commands own their action effects and execution.
use super::*;
pub(super) enum Command {
    SleepTimer(sleep_timer_ui::Command),
    CopySelectedSubtitle,
    CopySelection(String),
    SavedClips(Vec<clip_marks::Saved>),
    Play,
    Seek(f64),
    SeekTo(f64),
    Boundary(f64, bool),
    Word(f64, f64, String, bool),
    Rate(f64),
    Volume(f64),
    Mark(bool),
    #[cfg(feature = "probes")]
    Repeat,
    LoopMode(usize),
    Mute,
    Subtitle(i64, bool),
    Clip,
    AudioSaveCue(usize),
    VideoSaveCue(usize),
}
impl AppView {
    /// Starting playback makes the transcript follow the active cue again;
    /// a stale text selection would otherwise keep centering disabled.
    fn clear_subtitle_selection_for_playback(&mut self) {
        if !matches!(self.page.as_str(), "listening" | "video") {
            return;
        }
        self.subtitle_text.borrow_mut().clear();
        self.assistant.offer = None;
        if self.page == "listening" && self.audio.follow {
            if let Some(i) = self.audio.active {
                self.audio.center.request(i);
            }
        } else if self.page == "video"
            && self.video.follow
            && let Some(i) = self.video.active
        {
            self.video.center.request(i);
        }
    }
}

impl Command {
    pub(super) fn effects(&self, app: &AppView) -> Effects {
        Effects {
            restore_focus: (app.page == "listening"
                && matches!(
                    self,
                    Command::Play
                        | Command::Seek(..)
                        | Command::SeekTo(..)
                        | Command::Word(..)
                        | Command::Rate(..)
                ))
                || (matches!(app.page.as_str(), "discover" | "flashcard")
                    && matches!(self, Command::Play | Command::Rate(..)))
                || (app.page == "video"
                    && matches!(
                        self,
                        Command::Play
                            | Command::Seek(..)
                            | Command::SeekTo(..)
                            | Command::Boundary(..)
                            | Command::Rate(..)
                            | Command::Volume(..)
                            | Command::Mark(..)
                            | Command::LoopMode(..)
                            | Command::Mute
                    ))
                || (app.page == "video" && {
                    #[cfg(feature = "probes")]
                    {
                        matches!(self, Command::Repeat)
                    }
                    #[cfg(not(feature = "probes"))]
                    {
                        false
                    }
                }),
            sync_audio_mode: app.page == "listening"
                && matches!(
                    self,
                    Command::Boundary(..) | Command::Word(..) | Command::Mark(..)
                ),
            // A–B and single-track loop own the playback range, so they leave
            // sentence repeat. Turning looping off (`0`) and toggling auto-next
            // must keep the mode the user is practising.
            leave_video_sentence: match self {
                Command::Seek(..) | Command::SeekTo(..) | Command::Subtitle(..) => true,
                #[cfg(feature = "probes")]
                Command::Repeat => true,
                Command::LoopMode(mode) => {
                    clarora_gpui::video_repeat::loop_mode_clears_sentence(*mode)
                }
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
            Command::SleepTimer(command) => app.change_sleep_timer(command, window, cx),
            Command::Play => {
                app.media.sleep.hold = false;
                app.learning_skills.open_word_popover = None;
                if app.handle_audio_sense_play()? {
                    return Ok(());
                }
                if matches!(app.page.as_str(), "flashcard" | "discover")
                    && let Some(card) = app.current_card().filter(|c| !c.media.is_empty())
                {
                    let card_active = matches!(
                        app.media.session.owner(),
                        Some(PlaybackOwner::Card { kind, id })
                            if card.kind == kind.as_str() && card.id == id.as_str()
                    ) && app.media.session.path.as_deref()
                        == Some(Path::new(&card.media));
                    let snapshot = app.media.player.snapshot();
                    let at_end = snapshot.eof
                        || (card.end > 0. && snapshot.position >= card.end - 0.15)
                        || (snapshot.duration > 0.
                            && snapshot.position >= snapshot.duration - 0.15);
                    if !card_active || at_end {
                        app.media.preloaded_index = None;
                        app.play_card_manual();
                        return Ok(());
                    }
                }
                ensure!(app.media.session.owner().is_some(), "请先选择要播放的材料");
                if (app.audio_preview_active() || app.video_preview_active())
                    && app.media.player.snapshot().eof
                {
                    app.media.player.command(["seek", "0", "absolute+exact"]);
                    app.media.player.set("pause", "no");
                    return Ok(());
                }
                if app.restart_finished_audio_sentence()? {
                    app.clear_subtitle_selection_for_playback();
                    return Ok(());
                }
                if app.restart_finished_audio_track()? {
                    app.clear_subtitle_selection_for_playback();
                    return Ok(());
                }
                let video_was_paused = app.page == "video" && app.video_playback_paused();
                if app.toggle_pending_video_start() {
                    if video_was_paused {
                        app.clear_subtitle_selection_for_playback();
                    }
                    return Ok(());
                }
                let paused = app.media.player.snapshot().paused;
                app.clear_finished_video_sentence_repeat();
                if app.page == "listening" {
                    app.invalidate_blind();
                }
                if paused {
                    app.clear_subtitle_selection_for_playback();
                }
                app.media
                    .player
                    .set("pause", if paused { "no" } else { "yes" });
            }

            Command::Seek(delta) => {
                app.clear_subtitle_selection_for_playback();
                if app.handle_audio_sense_seek_relative(delta)? {
                    return Ok(());
                }
                if app.handle_card_seek_relative(delta) {
                    return Ok(());
                }
                if app.seek_audio_repeat(app.media.player.snapshot().position + delta, false)? {
                    return Ok(());
                }
                if app.page == "listening" {
                    app.invalidate_blind();
                    app.audio.blind_settle_until =
                        Some(Instant::now() + Duration::from_millis(200));
                }
                app.media.player.command([
                    "seek".into(),
                    delta.to_string(),
                    "relative+exact".into(),
                ])
            }

            Command::Word(start, end, word, extend) => {
                ensure!(
                    !(app.page == "listening" && app.sense_active()),
                    "请先返回字幕模式。"
                );
                ensure!(
                    !(app.page == "listening" && app.audio.blind.enabled),
                    "请先切回字幕模式"
                );
                if !app.audio.clip_mode {
                    app.clear_subtitle_selection_for_playback();
                    if app.seek_audio_repeat(start, true)? {
                        return Ok(());
                    }
                    app.media.player.command([
                        "seek".into(),
                        start.to_string(),
                        "absolute+exact".into(),
                    ]);
                    app.media.player.set("pause", "no");
                } else {
                    let start = if extend {
                        app.media.session.loop_a.unwrap_or(start).min(start)
                    } else {
                        start
                    };
                    let end = if extend {
                        app.media.session.loop_b.unwrap_or(end).max(end)
                    } else {
                        end
                    };
                    app.media.session.loop_a = Some(start);
                    app.media.session.loop_b = Some(end);
                    app.media.session.mode = PlaybackMode::Ab;
                    let (front, back) = subtitles::excerpt(&app.audio.cues, start, end);
                    app.set_audio_clip_draft(
                        start,
                        end,
                        if front.is_empty() { word } else { front },
                        back,
                        window,
                        cx,
                    );
                    app.media.player.command([
                        "seek".into(),
                        start.to_string(),
                        "absolute+exact".into(),
                    ]);
                    app.media.player.set("pause", "no");
                    app.report_status(
                        FeedbackKind::Info,
                        "已选中词语，可调整 A/B 边界、保存片段或询问 AI；时间按字幕长度估算".into(),
                    );
                }
            }

            Command::Boundary(time, start) => {
                ensure!(
                    !(app.page == "listening" && app.sense_active()),
                    "请先返回字幕模式。"
                );
                if app.page == "listening" {
                    app.remember_audio_repeat_before_clip();
                } else if app.page == "video" {
                    if app.video.clip_saved_repeat_mode.is_none()
                        && app.media.session.mode != PlaybackMode::Ab
                    {
                        app.video.clip_saved_repeat_mode = Some(app.media.session.mode);
                    }
                    if app.video.clip_saved_sentence_repeat.is_none() {
                        app.video.clip_saved_sentence_repeat = Some(app.video.sentence_repeat);
                    }
                    app.clear_video_sentence_repeat();
                }
                let time = time.clamp(0., app.media.snapshot.duration.max(time));
                if start {
                    app.media.session.loop_a = Some(
                        time.min(app.media.session.loop_b.unwrap_or(f64::MAX) - 0.02)
                            .max(0.),
                    );
                } else {
                    app.media.session.loop_b =
                        Some(time.max(app.media.session.loop_a.unwrap_or(0.) + 0.02));
                }
                if let (Some(a), Some(b)) = (app.media.session.loop_a, app.media.session.loop_b) {
                    app.media.session.mode = PlaybackMode::Ab;
                    if app.page == "listening" {
                        let (front, back) = subtitles::excerpt(&app.audio.cues, a, b);
                        app.set_audio_clip_draft(a, b, front, back, window, cx);
                    } else if app.page == "video"
                        && let Some(path) = app.media.session.path.clone()
                    {
                        let (front, back) = subtitles::excerpt(&app.video.cues, a, b);
                        app.set_video_clip_draft(&path, a, b, front, back, window, cx);
                    }
                }
            }

            Command::SeekTo(time) => {
                app.clear_subtitle_selection_for_playback();
                app.learning_skills.open_word_popover = None;
                if app.handle_audio_sense_seek_to(time)? {
                    return Ok(());
                }
                if app.handle_card_seek_to(time) {
                    return Ok(());
                }
                if app.seek_audio_repeat(time, false)? {
                    return Ok(());
                }
                if app.page == "listening" {
                    app.invalidate_blind();
                    app.audio.blind_settle_until =
                        Some(Instant::now() + Duration::from_millis(200));
                }
                app.media
                    .player
                    .command(["seek".into(), time.to_string(), "absolute+exact".into()])
            }

            Command::Rate(rate) => {
                let rate = clarora_gpui::media::normalize_rate(rate);
                app.media.rate = rate;
                app.media.player.set("speed", rate);
            }

            Command::Volume(volume) => {
                app.media.volume = volume.clamp(0., 100.);
                app.media.apply_playback_volume();
            }

            Command::LoopMode(mode) => {
                if app.page == "listening" {
                    app.set_audio_repeat_mode(mode)?;
                    return Ok(());
                }
                ensure!(mode <= 2, "循环模式无效");
                if mode == 2 {
                    ensure!(
                        app.media
                            .session
                            .loop_a
                            .zip(app.media.session.loop_b)
                            .is_some_and(|(a, b)| b > a),
                        "请先设置有效的 A/B 范围"
                    );
                }
                app.video.clip_saved_repeat_mode = None;
                app.video.clip_saved_sentence_repeat = None;
                app.media.session.mode = PlaybackMode::from_index(mode);
            }

            Command::Mute => {
                if app.media.volume > 0. {
                    app.media.volume_before_mute = app.media.volume;
                    app.media.volume = 0.;
                } else {
                    app.media.volume = app.media.volume_before_mute.max(1.);
                }
                app.media.apply_playback_volume();
            }

            Command::Mark(start) => {
                ensure!(
                    !(app.page == "listening" && app.sense_active()),
                    "请先返回字幕模式。"
                );
                if app.page == "listening" {
                    app.remember_audio_repeat_before_clip();
                } else if app.page == "video" {
                    if app.video.clip_saved_repeat_mode.is_none()
                        && app.media.session.mode != PlaybackMode::Ab
                    {
                        app.video.clip_saved_repeat_mode = Some(app.media.session.mode);
                    }
                    if app.video.clip_saved_sentence_repeat.is_none() {
                        app.video.clip_saved_sentence_repeat = Some(app.video.sentence_repeat);
                    }
                    app.clear_video_sentence_repeat();
                }
                if app.page == "video" || app.page == "listening" {
                    ensure!(
                        app.media.session.path.is_some() && app.media.snapshot.duration > 0.,
                        "请先打开可播放的媒体"
                    );
                    if start {
                        app.media.session.loop_a = Some(app.media.snapshot.position);
                        if app
                            .media
                            .session
                            .loop_b
                            .is_some_and(|b| b <= app.media.snapshot.position)
                        {
                            app.media.session.loop_b = None;
                            if app.media.session.mode == PlaybackMode::Ab {
                                app.media.session.mode = PlaybackMode::Normal;
                            }
                        }
                    } else {
                        let a = app.media.session.loop_a.context("请先设置 A 点")?;
                        ensure!(app.media.snapshot.position > a, "B 点必须晚于 A 点");
                        app.media.session.loop_b = Some(app.media.snapshot.position);
                    }
                    if app
                        .media
                        .session
                        .loop_a
                        .zip(app.media.session.loop_b)
                        .is_some_and(|(a, b)| b > a)
                    {
                        app.media.session.mode = PlaybackMode::Ab;
                    }
                } else if start {
                    app.media.session.loop_a = Some(app.media.snapshot.position);
                } else {
                    app.media.session.loop_b = Some(app.media.snapshot.position);
                }
                if let (Some(a), Some(b)) = (app.media.session.loop_a, app.media.session.loop_b) {
                    ensure!(b > a, "B 点必须晚于 A 点");
                    app.media.session.mode = PlaybackMode::Ab;
                    if app.page == "listening" {
                        let (front, back) = subtitles::excerpt(&app.audio.cues, a, b);
                        app.set_audio_clip_draft(a, b, front, back, window, cx);
                    } else if app.page == "video"
                        && let Some(path) = app.media.session.path.clone()
                    {
                        let (front, back) = subtitles::excerpt(&app.video.cues, a, b);
                        app.set_video_clip_draft(&path, a, b, front, back, window, cx);
                    }
                }
            }

            #[cfg(feature = "probes")]
            Command::Repeat => {
                if app.page == "listening" {
                    if app.sense_active() {
                        app.exit_audio_sense_groups(true)?;
                    }
                    for offset in 1..=7 {
                        let mode = (app.audio.repeat_mode.index() + offset) % 7;
                        if mode == 2
                            && !app
                                .media
                                .session
                                .loop_a
                                .zip(app.media.session.loop_b)
                                .is_some_and(|(a, b)| b > a)
                        {
                            continue;
                        }
                        if mode >= 5 && app.audio.cues.is_empty() {
                            continue;
                        }
                        app.set_audio_repeat_mode(mode)?;
                        break;
                    }
                } else {
                    app.media.session.mode = PlaybackMode::from_index(
                        (app.media.session.mode.index() + 1)
                            % if app.page == "video" { 3 } else { 5 },
                    );
                }
            }

            Command::Subtitle(key, secondary) => {
                app.media.player.set(
                    if secondary { "secondary-sid" } else { "sid" },
                    if key == 0 {
                        "no".into()
                    } else {
                        key.to_string()
                    },
                );
                if !secondary {
                    app.video.caption_source = if key == 0 {
                        VideoCaptionSource::Hidden
                    } else {
                        VideoCaptionSource::Track
                    };
                }
            }

            Command::CopySelectedSubtitle => {
                let selected = app.subtitle_text.borrow().selection_text();
                ensure!(!selected.is_empty(), "请先拖选字幕文字");
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
                app.report_status(FeedbackKind::Info, "已复制选中文字".into());
            }

            Command::CopySelection(selected) => {
                ensure!(!selected.trim().is_empty(), "请先拖选文字");
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
                app.report_status(FeedbackKind::Info, "已复制选中文字".into());
            }

            Command::SavedClips(saved) => app.show_saved_clips(saved, window, cx),

            Command::Clip => {
                ensure!(
                    !app.audio_preview_active() && !app.video_preview_active(),
                    "请先导入媒体再保存片段"
                );
                ensure!(
                    !(app.page == "listening" && app.sense_active()),
                    "请先返回字幕模式再保存片段"
                );
                ensure!(
                    !(app.page == "listening" && app.audio.blind.enabled),
                    "请先切回字幕模式再保存片段"
                );
                let path = app.media.session.path.clone().context("请先打开媒体")?;
                let (a, b) = app.clip_range().context("请先设置 A 点")?;
                let is_audio = app.page == "listening";
                if is_audio {
                    app.media.session.loop_a = Some(a);
                    app.media.session.loop_b = Some(b);
                    app.media.session.mode = PlaybackMode::Ab;
                }
                let draft_owner = if is_audio {
                    format!("audio:{}", app.audio.current_id)
                } else {
                    format!("video:{}", path.to_string_lossy())
                };
                let expected = AppView::clip_draft_key(&draft_owner, a, b);
                let (mut front, mut back) =
                    if app.audio.clip_draft_source.as_ref() == Some(&expected) {
                        (
                            app.value(crate::InputKey::ClipFront, cx),
                            app.value(crate::InputKey::ClipBack, cx),
                        )
                    } else {
                        (String::new(), String::new())
                    };
                if front.trim().is_empty() {
                    let cues = if is_audio {
                        &app.audio.cues
                    } else {
                        &app.video.cues
                    };
                    let (excerpt, translation) = subtitles::excerpt(cues, a, b);
                    if !excerpt.trim().is_empty() {
                        front = excerpt;
                        back = translation;
                        if is_audio {
                            app.set_audio_clip_draft(a, b, front.clone(), back.clone(), window, cx);
                        } else {
                            app.set_video_clip_draft(
                                &path,
                                a,
                                b,
                                front.clone(),
                                back.clone(),
                                window,
                                cx,
                            );
                        }
                    }
                }
                ensure!(!front.trim().is_empty(), "所选范围没有可保存的字幕原文");
                let source = if is_audio {
                    clip_marks::Source::audio(&app.audio.current_id)
                } else {
                    clip_marks::Source::video_for(&app.lib, &path)
                };
                app.begin_scoped(
                    TaskScope::Application,
                    "正在导出片段…",
                    move |lib, cancel, _| {
                        clip_marks::save(&lib, source, &path, a, b, &front, &back, &cancel)?;
                        Ok(if is_audio {
                            Outcome::ClipSaved
                        } else {
                            Outcome::VideoClipSaved
                        })
                    },
                );
            }

            Command::AudioSaveCue(index) | Command::VideoSaveCue(index) => {
                ensure!(!app.tasks.foreground.is_running(), "请等待当前任务完成");
                let path = app.media.session.path.clone().context("请先打开媒体")?;
                let (cues, source) = if matches!(self, Command::AudioSaveCue(_)) {
                    ensure!(
                        app.page == "listening"
                            && !app.audio.blind.enabled
                            && app.media.session.is_audio(&app.audio.current_id),
                        "请先打开当前音频并显示字幕"
                    );
                    (
                        &app.audio.cues,
                        clip_marks::Source::audio(&app.audio.current_id),
                    )
                } else {
                    ensure!(
                        app.page == "video"
                            && app.media.session.is_video()
                            && app.video.path.as_ref() == Some(&path),
                        "请先打开本地视频"
                    );
                    (
                        &app.video.cues,
                        clip_marks::Source::video_for(&app.lib, &path),
                    )
                };
                let cue = cues.get(index).context("字幕已改变，请重试")?.clone();
                let (front, back) = subtitles::languages(std::slice::from_ref(&cue));
                ensure!(!front.trim().is_empty(), "本句没有可保存的原文");
                app.begin_scoped(
                    TaskScope::Application,
                    "正在导出本句…",
                    move |lib, cancel, _| {
                        clip_marks::save(
                            &lib, source, &path, cue.start, cue.end, &front, &back, &cancel,
                        )?;
                        Ok(Outcome::Message("本句已存为闪卡，字幕已加下划线".into()))
                    },
                );
            }
        }
        Ok(())
    }
}

pub(super) fn leave(app: &mut AppView, changed: bool) {
    app.media.player.set("pause", "yes");
    app.media.preloader.set("pause", "yes");
    app.media.preloaded_index = None;
    if changed {
        if app.media.session.owner() == Some(&PlaybackOwner::Speaking) {
            app.stop_speaking_prompt();
        } else {
            app.media.release();
        }
    }
}
