use super::*;
use std::rc::Rc;

#[derive(Clone, Debug)]
pub(super) enum Command {
    Start(u64),
    Custom,
    Extend(u64),
    EndOfMedia,
    Fade,
    Continuous,
    Cancel,
}

impl app_state::PlaybackState {
    pub(super) fn apply_playback_volume(&mut self) {
        let gain = self.sleep.gain(focus_timer::now_ms());
        let volume = if gain == 1. {
            self.volume
        } else {
            (self.volume * gain * 2.).round() / 2.
        };
        if self.applied_sleep_volume != Some(volume) {
            self.player.set("volume", volume);
            self.applied_sleep_volume = Some(volume);
        }
    }
}

impl AppView {
    pub(super) fn sleep_timer_menu(
        &self,
        id: &'static str,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let ui = self.ui_lang;
        let timer = &self.media.sleep;
        let label = if let Some(seconds) = timer.remaining(focus_timer::now_ms()) {
            format!("☾ {:02}:{:02}", seconds / 60, seconds % 60)
        } else if timer.active() {
            ui.text("☾ 播完停止", "☾ Al terminar").to_string()
        } else {
            if self.page == "video" {
                "☾".to_string()
            } else {
                ui.text("☾ 睡眠定时", "☾ Temporizador").to_string()
            }
        };
        let mut options = Vec::new();
        let mut item = |label: String, command, checked, disabled| {
            options.push((label, Action::SleepTimer(command), checked, disabled));
        };
        if let Some(seconds) = timer.remaining(focus_timer::now_ms()) {
            let end = chrono::Local::now() + chrono::Duration::seconds(seconds as i64);
            item(
                format!(
                    "{} {}",
                    ui.text("预计停止", "Fin previsto"),
                    end.format("%H:%M")
                ),
                Command::Cancel,
                false,
                true,
            );
            for minutes in [5, 15] {
                item(
                    format!("+{minutes} {}", ui.text("分钟", "min")),
                    Command::Extend(minutes),
                    false,
                    false,
                );
            }
        }
        let mut presets = vec![10, 15, 20, 30, 45, 60];
        if !presets.contains(&timer.minutes) {
            presets.push(timer.minutes);
            presets.sort_unstable();
        }
        for minutes in presets {
            item(
                format!("{minutes} {}", ui.text("分钟", "min")),
                Command::Start(minutes),
                timer.minutes == minutes,
                false,
            );
        }
        item(
            ui.text("自定义时长…", "Duración personalizada…").into(),
            Command::Custom,
            false,
            false,
        );
        item(
            ui.text(
                "播完当前媒体后停止",
                "Parar al acabar · reproducción normal",
            )
            .into(),
            Command::EndOfMedia,
            timer.until_end.is_some(),
            !self.sleep_can_stop_at_end(),
        );
        item(
            ui.text("结束前 60 秒渐弱", "Bajar volumen durante el último minuto")
                .into(),
            Command::Fade,
            timer.fade,
            false,
        );
        if self.page == "listening" && self.media.session.mode != PlaybackMode::AcrossGroups {
            item(
                ui.text("在当前练习组继续播放", "Continuar con el siguiente audio")
                    .into(),
                Command::Continuous,
                timer.continuous,
                false,
            );
        }
        if timer.active() {
            item(
                ui.text("取消定时", "Cancelar temporizador").into(),
                Command::Cancel,
                false,
                false,
            );
        }
        if self.page == "listening"
            && self.media.session.is_audio(&self.audio.current_id)
            && !self.sense_active()
            && self.audio.review.is_none()
        {
            let across = self.media.session.mode == PlaybackMode::AcrossGroups;
            options.push((
                ui.text("跨组循环", "Repetir todos los grupos").into(),
                Action::AudioRepeat(if across {
                    0
                } else {
                    PlaybackMode::AcrossGroups.index()
                }),
                across,
                false,
            ));
        }
        self.player_menu(id, label, options, cx)
    }

    fn sleep_can_stop_at_end(&self) -> bool {
        self.media.session.owner().is_some()
            && matches!(
                self.media.session.mode,
                PlaybackMode::Normal | PlaybackMode::AcrossGroups
            )
            && self.media.session.sentence().is_none()
            && (self.page != "video" || self.video.sentence_repeat.is_none())
            && !self.sense_active()
            && self.audio.review.is_none()
    }

    pub(super) fn change_sleep_timer(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ui = self.ui_lang;
        let preference = match command {
            Command::Start(_) => Some("sleep_timer_minutes"),
            Command::Fade => Some("sleep_timer_fade"),
            Command::Continuous => Some("sleep_timer_continuous"),
            _ => None,
        };
        match command {
            Command::Start(minutes) => {
                self.media.sleep.start(focus_timer::now_ms(), minutes);
                let end = chrono::Local::now() + chrono::Duration::minutes(minutes as i64);
                self.report_status(
                    FeedbackKind::Info,
                    format!(
                        "{} {}",
                        ui.text("预计停止播放", "La reproducción se detendrá a las"),
                        end.format("%H:%M")
                    ),
                );
            }
            Command::Custom => {
                let state = cx.new(|cx| {
                    InputState::new(window, cx).placeholder(ui.text("1–480 分钟", "1–480 minutos"))
                });
                let owner = cx.entity().downgrade();
                let error = Rc::new(std::cell::Cell::new(false));
                let input = state.clone();
                window.open_alert_dialog(cx, move |dialog, _, _| {
                    let owner = owner.clone();
                    let state = state.clone();
                    let invalid = error.clone();
                    dialog
                        .title(ui.text("自定义睡眠定时", "Temporizador personalizado"))
                        .confirm()
                        .button_props(
                            DialogButtonProps::default()
                                .cancel_text(ui.text("取消", "Cancelar"))
                                .ok_text(ui.text("开始定时", "Iniciar")),
                        )
                        .child(Input::new(&state))
                        .when(error.get(), |dialog| {
                            dialog.child(ui.text(
                                "请输入 1–480 的整数。",
                                "Introduce un entero entre 1 y 480.",
                            ))
                        })
                        .on_ok(move |_, window, cx| {
                            let value = state.read(cx).value();
                            let Some(minutes) = value
                                .trim()
                                .parse::<u64>()
                                .ok()
                                .filter(|n| (1..=480).contains(n))
                            else {
                                invalid.set(true);
                                window.refresh();
                                return false;
                            };
                            let _ = owner.update(cx, |this, cx| {
                                this.change_sleep_timer(Command::Start(minutes), window, cx)
                            });
                            true
                        })
                });
                input.update(cx, |state, cx| state.focus(window, cx));
            }
            Command::Extend(minutes) => self.media.sleep.extend(minutes),
            Command::EndOfMedia => {
                if self.sleep_can_stop_at_end() {
                    self.media.sleep.cancel();
                    self.media.sleep.until_end = Some(self.media.session.revision());
                }
            }
            Command::Fade => self.media.sleep.fade = !self.media.sleep.fade,
            Command::Continuous => self.media.sleep.continuous = !self.media.sleep.continuous,
            Command::Cancel => self.media.sleep.cancel(),
        }
        if let Some(key) = preference {
            let value = match key {
                "sleep_timer_minutes" => self.media.sleep.minutes.to_string(),
                "sleep_timer_fade" => self.media.sleep.fade.to_string(),
                _ => self.media.sleep.continuous.to_string(),
            };
            if let Err(error) = self.lib.set_setting(key, &value) {
                self.report_status(FeedbackKind::Error, format!("{error:#}"));
            }
        }
        self.media.apply_playback_volume();
        cx.notify();
    }

    pub(super) fn poll_sleep_timer(&mut self) -> bool {
        if !self.media.sleep.active() {
            return false;
        }
        let now = focus_timer::now_ms();
        if let Some(revision) = self.media.sleep.until_end
            && (revision != self.media.session.revision() || !self.sleep_can_stop_at_end())
        {
            self.media.sleep.cancel();
            return true;
        }
        let ended = self.media.snapshot.eof;
        if self.media.sleep.expired(now, ended) {
            self.media.player.set("pause", "yes");
            self.media.preloader.set("pause", "yes");
            if let Some(pending) = self.video.pending_start.as_mut() {
                pending.paused = true;
            }
            if self.audio.pending_repeat_pause.is_some() {
                self.audio.pending_repeat_pause = Some(true);
            }
            self.save_media_position();
            self.save_video_progress();
            self.media.sleep.stop();
            self.media.apply_playback_volume();
            if self.timer.active_round() && self.timer.is_running() {
                let _ = self.timer.toggle(&self.lib, now);
            }
            return true;
        }
        self.media.apply_playback_volume();
        let remaining = self.media.sleep.remaining(now);
        if remaining != self.media.sleep.shown_seconds {
            self.media.sleep.shown_seconds = remaining;
            true
        } else {
            false
        }
    }
}
