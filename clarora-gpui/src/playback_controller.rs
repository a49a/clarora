//! Playback clock and native-player events; no page rendering.
use super::*;

impl AppView {
    pub(super) fn poll_meditation(&mut self) -> bool {
        if !self.meditation.running {
            return false;
        }
        let now = Instant::now();
        let delta_ms = self
            .meditation
            .last_tick
            .map(|prev| now.saturating_duration_since(prev).as_millis() as u64)
            .unwrap_or(0);
        self.meditation.last_tick = Some(now);
        if delta_ms == 0 {
            return false;
        }
        self.meditation.elapsed_ms = self.meditation.elapsed_ms.saturating_add(delta_ms);
        if delta_ms >= self.meditation.remaining_ms {
            self.meditation.remaining_ms = 0;
            self.meditation.running = false;
            self.meditation.completed = true;
            self.meditation.last_tick = None;
            if self.media.session.owner() == Some(&PlaybackOwner::Background) {
                self.media.player.set("pause", "yes");
            }
            self.play_timer_chime(timer_chimes::Cue::End);
            self.report_status(
                FeedbackKind::Info,
                self.ui_lang
                    .text(
                        "冥想已完成，慢慢回到学习节奏",
                        "Meditación completada. Vuelve despacio al estudio",
                    )
                    .into(),
            );
            return true;
        }
        self.meditation.remaining_ms -= delta_ms;
        self.page == "meditation"
    }

    pub(super) fn poll_browser_usage(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        match self.browser_usage.poll(
            &self.lib,
            now,
            clarora_gpui::data::current_study_day,
            browser_usage::chrome_is_active,
        ) {
            Ok(true) if self.page == "stats" => cx.notify(),
            Ok(_) => {}
            Err(error) => {
                let message = match self.ui_lang {
                    UiLang::Zh => format!("Chrome 使用时长保存失败：{error:#}"),
                    UiLang::Es => {
                        format!("No se pudo guardar el tiempo de uso de Chrome: {error:#}")
                    }
                };
                self.report_status(FeedbackKind::Error, message);
            }
        }
    }

    pub(super) fn flush_browser_usage(&mut self) -> Result<()> {
        self.browser_usage.flush(&self.lib)
    }

    pub(super) fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.telemetry_refresh_preview(window, cx);
        self.poll_browser_usage(cx);
        let focus_changed = self.poll_focus_mode(window, cx);
        let data_changed = self.poll_data(window, cx);
        self.media.preloader.set_video_target(0, 0, false);
        if self.video_frame_path().is_none() {
            self.media.player.set_video_target(0, 0, false);
        }
        let chat_running = self.chat.running;
        let chat_changed = self.poll_chat(window, cx);
        let chat_running_changed = chat_running != self.chat.running;
        self.poll_auto_cloud_sync(window, cx);
        if self.poll_close(window, cx) {
            self.flush_media_stats();
            return;
        }
        if self.poll_speaking_waveform() {
            cx.notify();
        }
        if self.poll_meditation() {
            cx.notify();
        }
        #[cfg(feature = "probes")]
        if self.poll_diagnostic(window, cx) {
            return;
        }
        if let Some(rx) = &self.audio.waveform_rx
            && let Ok(result) = rx.try_recv()
        {
            match result {
                Ok(waveform) => self.audio.waveform = Some(waveform),
                Err(error) => {
                    self.report_status(FeedbackKind::Error, format!("波形读取失败：{error}"))
                }
            }
            self.audio.waveform_rx = None;
            cx.notify();
        }
        if self.poll_short_merge_scan(cx) {
            cx.notify();
        }
        if self.poll_merge_manage_scan(cx) {
            cx.notify();
        }
        if self.poll_audio_discover(cx) {
            cx.notify();
        }
        if self.poll_video_discover(cx) {
            cx.notify();
        }
        let poll_delta = self.media.poll();
        let sleep_changed = self.poll_sleep_timer();
        let card_playback_changed = !self.media.sleep.hold && self.poll_card_playback();
        // Windows shutdown/restart does not always run the normal close hook.
        // Checkpoint the current media position periodically so at most a few
        // seconds are lost even when the process is terminated by the OS.
        if self.position_checkpoint.elapsed() >= Duration::from_secs(15) {
            self.position_checkpoint = Instant::now();
            if !self.media.snapshot.paused && !self.media.snapshot.path.is_empty() {
                self.save_media_position();
            }
        }
        let mut audio_active_changed = false;
        if self.page == "listening"
            && matches!(self.media.session.owner(), Some(PlaybackOwner::Audio(_)))
        {
            let active = video_subtitles::active(&self.audio.cues, self.media.snapshot.position);
            if active != self.audio.active {
                self.audio.active = active;
                self.audio.current_scroll.set_offset(Point::default());
                audio_active_changed = true;
                if self.audio.follow
                    && !self.has_subtitle_selection()
                    && !self.audio.clip_mode
                    && let Some(i) = active
                {
                    if self.media.snapshot.paused
                        || self.audio.layout != crate::app_state::AudioLayout::Immersive
                        || self.audio.blind.enabled
                    {
                        self.audio.center.request(i);
                    } else {
                        self.audio.center.advance(i);
                    }
                }
            }
        } else if self.page == "listening"
            && self.audio_preview_active()
            && !self.audio.discover.preview_cues.is_empty()
        {
            let active = video_subtitles::active(
                &self.audio.discover.preview_cues,
                self.media.snapshot.position,
            );
            if active != self.audio.discover.preview_active_cue {
                self.audio.discover.preview_active_cue = active;
                audio_active_changed = true;
                if self.audio.discover.preview_follow
                    && let Some(i) = active
                {
                    if self.media.snapshot.paused
                        || self.audio.layout != crate::app_state::AudioLayout::Immersive
                    {
                        self.audio.discover.preview_center.request(i);
                    } else {
                        self.audio.discover.preview_center.advance(i);
                    }
                }
            }
        }
        let mut video_active_changed = false;
        if self.page == "video" && self.media.session.owner() == Some(&PlaybackOwner::Video) {
            let active = self.video.active_at(self.media.snapshot.position);
            if active != self.video.active {
                self.video.active = active;
                video_active_changed = true;
                if self.video.follow
                    && !self.has_subtitle_selection()
                    && !self.video.precision
                    && let Some(i) = active
                {
                    if self.media.snapshot.paused
                        || self.video.side_by_side
                        || self.video.transcript_open
                    {
                        self.video.center.request(i);
                    } else {
                        self.video.center.advance(i);
                    }
                }
            }
        } else if self.page == "video"
            && self.video_preview_active()
            && !self.video.discover.preview_cues.is_empty()
        {
            let active = video_subtitles::active(
                &self.video.discover.preview_cues,
                self.media.snapshot.position,
            );
            if active != self.video.discover.preview_active_cue {
                self.video.discover.preview_active_cue = active;
                if let Some(i) = active {
                    self.video.discover.preview_center.request(i);
                }
                video_active_changed = true;
            }
        }
        let full_playback_change = matches!(poll_delta, app_state::PollDelta::Full);
        let mut panel_changed = video_active_changed || full_playback_change;
        let playback_changed = match poll_delta {
            app_state::PollDelta::Unchanged => video_active_changed || audio_active_changed,
            app_state::PollDelta::Full => {
                self.video.last_ui_position = self.media.snapshot.position;
                true
            }
            app_state::PollDelta::PositionOnly => {
                if self.page == "video"
                    && !video_active_changed
                    && !self.video.seek_dragging
                    && self.media.session.mode == PlaybackMode::Normal
                    && self.media.session.video_sentence().is_none()
                {
                    let pos = self.media.snapshot.position;
                    let dur = self.media.snapshot.duration;
                    let step = (dur / 400.0).clamp(0.25, 1.0);
                    let ui_position_changed = !self.video.last_ui_position.is_finite()
                        || (pos - self.video.last_ui_position).abs() >= step
                        || pos.floor() as i64 != self.video.last_ui_position.floor() as i64;
                    if ui_position_changed {
                        self.video.last_ui_position = pos;
                        true
                    } else {
                        false
                    }
                } else {
                    self.video.last_ui_position = self.media.snapshot.position;
                    true
                }
            }
        };
        let mut blind_changed = false;
        if self.audio.blind.enabled {
            if let Some((started, audio, target)) = self.audio.blind_pending.clone() {
                let valid = self.page == "listening"
                    && audio == self.audio.current_id
                    && !self.tasks.foreground.is_running()
                    && self
                        .media
                        .session
                        .path
                        .as_ref()
                        .is_some_and(|p| p.to_string_lossy() == self.media.snapshot.path)
                    && self.audio.cues.iter().any(|c| {
                        c.start == target.cue.start
                            && c.end == target.cue.end
                            && c.text == target.cue.text
                    });
                if !valid
                    || started.elapsed() > Duration::from_secs(2)
                    || !self.media.snapshot.error.is_empty()
                {
                    self.invalidate_blind();
                    self.report_status(FeedbackKind::Error, "未能确认暂停，请重试查看原文".into());
                    blind_changed = true;
                } else if self.media.snapshot.paused
                    && started.elapsed() >= Duration::from_millis(80)
                {
                    if let Some(i) = self.audio.cues.iter().position(|c| {
                        c.start == target.cue.start
                            && c.end == target.cue.end
                            && c.text == target.cue.text
                    }) {
                        self.audio.scroll.scroll_to_reveal_item(i);
                    }
                    self.audio.blind.revealed = Some(target);
                    self.audio.blind_pending = None;
                    self.report_status(FeedbackKind::Info, "已暂停并显示所选字幕".into());
                    blind_changed = true;
                }
            } else if !self.media.snapshot.paused && self.audio.blind.revealed.is_some() {
                self.invalidate_blind();
                blind_changed = true;
            }
        }
        let subtitle_changed = self.poll_background_subtitles();
        panel_changed |= subtitle_changed || data_changed || chat_running_changed;
        let mut changed = self.poll_sentence_search();
        changed |= self.poll_learning_skill_occurrences(cx);
        changed |= self.poll_learning_skill_optimization(cx);
        changed |= sleep_changed
            || focus_changed
            || subtitle_changed
            || blind_changed
            || playback_changed
            || card_playback_changed
            || data_changed
            || chat_changed;
        let stats_snapshot = self.media.snapshot.clone();
        let stats_active =
            !stats_snapshot.paused && stats_snapshot.duration > 0. && self.page != "meditation";
        if self.settle_media_stats(&stats_snapshot, stats_active) && self.page == "stats" {
            self.refresh_view_data();
        }
        let tasks_changed = self.poll_tasks(window, cx);
        changed |= tasks_changed;
        changed |= self.poll_chatgpt(cx);
        changed |= self.poll_model_download();
        changed |= self.poll_audio_subtitles();
        let pending_changed = !self.media.sleep.hold && self.poll_pending_video_start();
        changed |= pending_changed;
        let sentence_changed = !self.media.sleep.hold && self.poll_video_sentence_repeat();
        changed |= sentence_changed;
        panel_changed |= tasks_changed || pending_changed || sentence_changed;
        changed |= !self.media.sleep.hold && self.poll_audio_sentence_repeat();
        changed |= !self.media.sleep.hold && self.poll_audio_review();
        changed |= self.poll_audio_sense_groups(cx);
        if !self.media.sleep.hold
            && let (Some(a), Some(b)) = (self.media.session.loop_a, self.media.session.loop_b)
            && !self.sense_active()
            && self.media.session.sentence().is_none()
            && self.media.session.mode == PlaybackMode::Ab
            && !self.media.snapshot.paused
            && self.media.snapshot.position >= b
        {
            self.media
                .player
                .command(["seek".into(), a.to_string(), "absolute+exact".into()]);
        }
        let sleep_audio_sequence = self.media.sleep.active()
            && self.media.sleep.continuous
            && self.media.sleep.until_end.is_none()
            && matches!(
                self.media.session.mode,
                PlaybackMode::Normal | PlaybackMode::Group | PlaybackMode::Continuous
            );
        if !self.media.sleep.hold
            && self.media.session.owner().is_some()
            && !self.sense_active()
            && self.media.session.sentence().is_none()
            && (self.page != "video" || self.media.session.mode != PlaybackMode::Normal)
        {
            if self.media.snapshot.duration > 0.
                && self.media.snapshot.position >= self.media.snapshot.duration - 0.1
            {
                if !self.media.session.end_handled {
                    self.media.session.end_handled = true;
                    if self.media.session.mode == PlaybackMode::Track {
                        self.media.player.command(["seek", "0", "absolute"]);
                        self.media.player.set("pause", "no");
                    } else if self.media.session.mode == PlaybackMode::AcrossGroups
                        && self.media.session.is_audio(&self.audio.current_id)
                        && self.media.sleep.until_end.is_none()
                    {
                        if let Some(row) = self.next_across_groups() {
                            self.open_audio(&row);
                        }
                    } else if self.media.session.is_audio(&self.audio.current_id)
                        && (sleep_audio_sequence
                            || matches!(
                                self.media.session.mode,
                                PlaybackMode::Group | PlaybackMode::Continuous
                            ))
                    {
                        let group = self
                            .audio
                            .library
                            .merges
                            .learning(&self.audio.audios, &self.audio.practice_id);
                        if let Some(index) = group
                            .iter()
                            .position(|r| text(r, "id") == self.audio.current_id)
                        {
                            let next = if index + 1 < group.len() {
                                Some(group[index + 1].clone())
                            } else if self.media.session.mode == PlaybackMode::Group
                                && !sleep_audio_sequence
                            {
                                group.first().map(|r| (*r).clone())
                            } else {
                                None
                            };
                            if let Some(row) = next {
                                self.open_audio(&row);
                            }
                        }
                    }
                }
            } else {
                self.media.session.end_handled = false;
            }
        }
        if self.page == "video"
            && self.media.session.is_video()
            && matches!(
                self.media.session.mode,
                PlaybackMode::Normal | PlaybackMode::Group | PlaybackMode::AcrossGroups
            )
            && self.media.session.video_sentence().is_none()
            && self.video.sentence_repeat.is_none()
        {
            let ended = {
                let snapshot = &self.media.snapshot;
                // A trailing prompt such as `(bell chimes)` can keep playback
                // running long after the final spoken cue; treat that cue and
                // its tail as the end of the learning content.
                clarora_gpui::video_repeat::content_finished(
                    &self.video.cues,
                    snapshot.position,
                    snapshot.duration,
                    f64::from(self.video.repeat_tail_ms) / 1000.,
                    snapshot.paused,
                    snapshot.eof,
                )
            };
            if !ended {
                self.media.session.end_handled = false;
                self.video.completion_marked = false;
            } else {
                self.complete_video_once();
            }
            if ended
                && !self.media.sleep.hold
                && self.media.sleep.until_end.is_none()
                && !self.media.session.end_handled
                && self.can_auto_advance_video(&self.media.snapshot)
            {
                self.media.session.end_handled = true;
                if self.advance_video_auto() {
                    panel_changed = true;
                    changed = true;
                }
            }
        }
        if let Some(error) = self.timer_chimes.take_error() {
            self.report_status(FeedbackKind::Error, format!("计时提示音播放失败：{error}"));
        }
        if self.timer_retry.is_none_or(|retry| Instant::now() >= retry) {
            match self.timer.tick(&self.lib, focus_timer::now_ms()) {
                Ok(Some(focused)) => {
                    self.focus_phase_completed(focused);
                    self.timer_retry = None;
                    changed = true;
                }
                Ok(None) => {}
                Err(error) => {
                    self.timer_retry = Some(Instant::now() + Duration::from_secs(3));
                    self.report_status(FeedbackKind::Error, format!("专注计时保存失败：{error:#}"));
                    changed = true;
                }
            }
        }
        let remaining = self.timer.display_seconds(focus_timer::now_ms());
        if remaining != self.timer_seconds {
            self.timer_seconds = remaining;
            changed = true;
        }
        let previous_context = self.chat.context.clone();
        let previous_error = self.chat.error.clone();
        self.sync_assistant(window, cx);
        changed |= previous_context != self.chat.context || previous_error != self.chat.error;
        if self.tasks.foreground.is_running()
            && let Some(started) = self.tasks.foreground.started()
        {
            let elapsed = started.elapsed().as_secs();
            if elapsed != self.tasks.progress_elapsed {
                self.tasks.progress_elapsed = elapsed;
                changed = true;
            }
        }
        changed |= self.tick_feedback();
        let video_animating = self.page == "video"
            && (self.video.center.animating() || self.video.discover.preview_center.animating());
        let audio_animating = self.page == "listening"
            && (self.audio.center.animating() || self.audio.discover.preview_center.animating());
        panel_changed |= video_animating;
        changed |= video_animating || audio_animating;
        if panel_changed && self.page == "video" {
            self.refresh_video_study_panel(cx);
            changed = true;
        }
        if changed {
            // Position-only and timer redraws keep the cached study panel;
            // panel-relevant tick changes were refreshed directly above.
            self.suppress_video_study_panel_refresh.set(true);
            cx.notify();
        }
    }

    /// Install bounded/infinite card repeats after the shared player has loaded
    /// the card's range, then mirror the player's pass count into UI state.
    fn poll_card_playback(&mut self) -> bool {
        if !matches!(self.page.as_str(), "flashcard" | "discover") {
            return false;
        }
        let Some(card) = self.current_card().filter(|card| !card.media.is_empty()) else {
            return false;
        };
        let target = clarora_gpui::flashcard_play_mode::target_key(&card.kind, &card.id);
        if self.card_playback.target != target {
            return false;
        }
        let active = matches!(
            self.media.session.owner(),
            Some(PlaybackOwner::Card { kind, id })
                if card.kind == kind.as_str() && card.id == id.as_str()
        ) && self.media.session.path.as_ref().is_some_and(|path| {
            clarora_gpui::video_progress::same_media_path(path, Path::new(&card.media))
        });
        if !active {
            return false;
        }
        let mode = self.card_playback.mode;
        if !mode.repeats() {
            return false;
        }
        let snapshot = self.media.snapshot.clone();
        if !self.card_playback.repeat_armed {
            if !self.card_playback.repeat_pending
                || snapshot.duration <= 0.
                || !clarora_gpui::video_progress::same_media_path(
                    Path::new(&snapshot.path),
                    Path::new(&card.media),
                )
            {
                return false;
            }
            let start = self
                .card_playback
                .repeat_start
                .unwrap_or_else(|| card.start.max(0.))
                .clamp(card.start.max(0.), snapshot.duration);
            let card_end = if card.end > card.start {
                card.end.min(snapshot.duration)
            } else {
                snapshot.duration
            };
            let end = self
                .card_playback
                .repeat_end
                .map(|end| end.min(card_end))
                .unwrap_or(card_end);
            if end <= start + 0.001 {
                return false;
            }
            match self.media.player.repeat_sentence(
                Path::new(&card.media),
                start,
                end,
                mode.total_passes(),
            ) {
                Ok(_) => {
                    self.card_playback.repeat_pending = false;
                    self.card_playback.repeat_armed = true;
                    self.card_playback.progress.restart_passes();
                }
                Err(error) => {
                    self.card_playback.repeat_pending = false;
                    self.report_status(
                        FeedbackKind::Error,
                        format!("闪卡重复播放启动失败：{error:#}"),
                    );
                }
            }
            return true;
        }
        let Some(repeat) = snapshot.sentence_repeat else {
            return false;
        };
        let mut changed = false;
        if repeat.current_play != self.card_playback.progress.pass() {
            self.card_playback
                .progress
                .sync_pass(mode, repeat.current_play);
            changed = true;
        }
        if repeat.finished && !self.card_playback.progress.finished() {
            self.card_playback.progress.finish(mode);
            changed = true;
        }
        changed
    }

    /// Seek inside the active flashcard clip without breaking the repeat/mode
    /// state machine. Returns false when the caller should apply the generic
    /// media seek instead.
    pub(super) fn handle_card_seek_to(&mut self, time: f64) -> bool {
        if !matches!(self.page.as_str(), "flashcard" | "discover") || !time.is_finite() {
            return false;
        }
        let Some(card) = self.current_card().filter(|card| !card.media.is_empty()) else {
            return false;
        };
        let active = matches!(
            self.media.session.owner(),
            Some(PlaybackOwner::Card { kind, id })
                if card.kind == kind.as_str() && card.id == id.as_str()
        ) && self.media.session.path.as_ref().is_some_and(|path| {
            clarora_gpui::video_progress::same_media_path(path, Path::new(&card.media))
        });
        if !active {
            return false;
        }
        let snapshot = self.media.snapshot.clone();
        if snapshot.duration <= 0.
            || !self.media.matches_snapshot(&snapshot)
            || !snapshot.error.is_empty()
        {
            return false;
        }
        let card_start = card.start.max(0.);
        let card_end = if card.end > card.start {
            card.end.min(snapshot.duration)
        } else {
            snapshot.duration
        };
        if card_end <= card_start {
            return false;
        }
        let margin = 0.001_f64.min((card_end - card_start) * 0.1);
        let target = time.clamp(card_start, (card_end - margin).max(card_start));
        let target_key = clarora_gpui::flashcard_play_mode::target_key(&card.kind, &card.id);
        let path = PathBuf::from(&card.media);
        // An armed repeat owns its phase/count; seek within it and keep the
        // pause state and progress intact.
        if let Some(repeat) = snapshot.sentence_repeat.as_ref().filter(|repeat| {
            !repeat.finished
                && clarora_gpui::video_progress::same_media_path(
                    Path::new(&repeat.path),
                    Path::new(&card.media),
                )
        }) && self
            .media
            .player
            .seek_sentence_repeat(&path, repeat.request_id, target)
            .is_ok()
        {
            self.media.session.end_handled = false;
            return true;
        }
        let zh_hidden = self.card_play_mode.is_chinese_first()
            && !self.revealed
            && !card.back.trim().is_empty();
        let mode = if zh_hidden {
            clarora_gpui::flashcard_play_mode::FlashcardPlayMode::ChineseFirst
        } else {
            self.card_play_mode
        };
        if self.card_playback.target != target_key {
            self.card_playback.begin(target_key, mode);
            self.card_playback.repeat_pending = false;
        }
        if mode.repeats() {
            if mode.is_blind() {
                // Finished blind cards stay visible; only a still-pending first
                // repeat adopts the new start. Never restart a finished blind
                // cycle from a progress-bar seek.
                if self.card_playback.repeat_pending {
                    self.card_playback.repeat_armed = false;
                    self.card_playback.repeat_start = Some(target);
                }
            } else {
                // Loop/custom modes start a fresh bounded/unbounded repeat at
                // the seek position; poll_card_playback arms it on the next tick.
                self.card_playback.repeat_pending = true;
                self.card_playback.repeat_armed = false;
                self.card_playback.repeat_start = Some(target);
                self.card_playback.progress.restart_passes();
            }
        }
        self.media
            .player
            .command(["seek".into(), target.to_string(), "absolute+exact".into()]);
        self.media.session.end_handled = false;
        true
    }

    pub(super) fn handle_card_seek_relative(&mut self, delta: f64) -> bool {
        if !matches!(self.page.as_str(), "flashcard" | "discover") || !delta.is_finite() {
            return false;
        }
        let Some(card) = self.current_card().filter(|card| !card.media.is_empty()) else {
            return false;
        };
        let active = matches!(
            self.media.session.owner(),
            Some(PlaybackOwner::Card { kind, id })
                if card.kind == kind.as_str() && card.id == id.as_str()
        );
        if !active {
            return true;
        }
        let position = self.media.snapshot.position + delta;
        self.handle_card_seek_to(position)
    }

    fn settle_media_stats(&mut self, snapshot: &Playback, active: bool) -> bool {
        let owner = match self.media.session.owner() {
            Some(PlaybackOwner::Audio(id)) => id.clone(),
            _ => String::new(),
        };
        if self.media.stats_owner != owner {
            // Settle the previous owner before MediaStats starts a new path;
            // otherwise a late flush would credit the newly selected audio.
            self.flush_media_stats();
            if self.media.stats.pending() > 0. {
                return false;
            }
            self.media.stats_owner = owner;
        }
        if !self.media.stats.observe(
            &snapshot.path,
            snapshot.position,
            self.media.rate,
            active,
            Instant::now(),
        ) {
            return false;
        }
        self.flush_media_stats()
    }

    pub(super) fn flush_media_stats(&mut self) -> bool {
        let seconds = self.media.stats.take();
        if seconds <= 0. {
            return false;
        }
        if let Err(error) = self.lib.stat("listen_seconds", seconds) {
            self.media.stats.restore(seconds);
            self.report_status(
                FeedbackKind::Error,
                format!("媒体播放时长保存失败：{error:#}"),
            );
            return false;
        }
        if !self.media.stats_owner.is_empty()
            && let Err(error) = self.lib.stat_audio(&self.media.stats_owner, seconds)
        {
            self.report_status(
                FeedbackKind::Error,
                format!("音频播放时长保存失败：{error:#}"),
            );
        }
        if self.media.session.is_audio(&self.audio.current_id) {
            let _ = self.lib.set_setting(
                "last_listening_position",
                &json!({"id":self.audio.current_id,"position":self.audio_saved_position()})
                    .to_string(),
            );
        }
        true
    }
}
