//! Page router dispatching the active section to its page view module.
use super::*;

#[cfg(feature = "probes")]
fn plan_stats_probe_child(key: impl Into<String>) -> Option<AnyElement> {
    crate::probes::ui_smoke_probe::calendar_probe_marker(&key.into())
}

#[cfg(not(feature = "probes"))]
fn plan_stats_probe_child(_key: impl Into<String>) -> Option<AnyElement> {
    None
}

impl AppView {
    /// Lightweight today summary shown beside the plan/stats tabs on the plan
    /// sub-page. Returns `None` when every tracked metric for today is zero.
    pub(super) fn plan_today_stats_summary(&self) -> Option<String> {
        let ui = self.ui_lang;
        let today = clarora_gpui::data::current_study_date()
            .format("%Y-%m-%d")
            .to_string();
        let focus_minutes = self
            .data
            .focus_by_day
            .get(&today)
            .copied()
            .unwrap_or(0.)
            .max(0.)
            .round() as u64;
        let mut listen_seconds = 0.;
        let mut review_count = 0.;
        for row in &self.data.stats {
            if text(row, "day") != today {
                continue;
            }
            listen_seconds += row["listen_seconds"].as_f64().unwrap_or(0.).max(0.);
            review_count += row["review_count"].as_f64().unwrap_or(0.).max(0.);
        }
        let listen_minutes = (listen_seconds / 60.).max(0.).round() as u64;
        let review_cards = review_count.round() as u64;
        let mut parts = Vec::new();
        if focus_minutes > 0 {
            parts.push(match ui {
                UiLang::Zh => format!("专注 {focus_minutes} 分钟"),
                UiLang::Es => format!("Enfoque {focus_minutes} min"),
            });
        }
        if listen_minutes > 0 {
            parts.push(match ui {
                UiLang::Zh => format!("听力 {listen_minutes} 分钟"),
                UiLang::Es => format!("Escucha {listen_minutes} min"),
            });
        }
        if review_cards > 0 {
            parts.push(match ui {
                UiLang::Zh => format!("复习 {review_cards} 卡"),
                UiLang::Es => format!("Repaso {review_cards} tarjetas"),
            });
        }
        if parts.is_empty() {
            return None;
        }
        Some(format!(
            "{}{} ›",
            ui.text("今日：", "Hoy: "),
            parts.join(" · ")
        ))
    }

    fn plan_stats_header(&self, cx: &mut Context<Self>) -> Div {
        let ui = self.ui_lang;
        let tabs = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .relative()
                    .children(plan_stats_probe_child("plan-stats-tab-plan"))
                    .child(
                        self.button(
                            "plan-stats-tab-plan",
                            ui.text("学习路线", "Ruta de estudio"),
                            Action::Page("plan".into()),
                            cx,
                        )
                        .outline()
                        .selected(self.page == "plan"),
                    ),
            )
            .child(
                div()
                    .relative()
                    .children(plan_stats_probe_child("plan-stats-tab-stats"))
                    .child(
                        self.button(
                            "plan-stats-tab-stats",
                            ui.text("学习统计", "Estadísticas"),
                            Action::Page("stats".into()),
                            cx,
                        )
                        .outline()
                        .selected(self.page == "stats"),
                    ),
            );
        let chip = (self.page == "plan")
            .then(|| self.plan_today_stats_summary())
            .flatten()
            .map(|summary| {
                div()
                    .relative()
                    .children(plan_stats_probe_child("plan-today-stats-chip"))
                    .child(
                        self.button(
                            "plan-today-stats-chip",
                            summary,
                            Action::Page("stats".into()),
                            cx,
                        )
                        .ghost()
                        .tooltip(ui.text("查看今日学习统计", "Ver estadísticas de hoy")),
                    )
            });
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .flex_wrap()
            .w_full()
            .child(tabs)
            .when_some(chip, |row, chip| row.child(chip))
    }

    pub(super) fn content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mut content = div().flex().flex_col().gap_5().w_full().when(
            matches!(self.page.as_str(), "listening" | "sentences" | "library"),
            |v| v.h_full().min_h_0(),
        );
        if matches!(self.page.as_str(), "plan" | "stats") {
            content = content.child(self.plan_stats_header(cx));
        }
        if matches!(self.page.as_str(), "flashcard" | "discover" | "saved") && !self.cards_ready() {
            return content
                .child(
                    panel(cx)
                        .child(if self.loads.error.is_empty() {
                            "正在读取学习卡片…".to_string()
                        } else {
                            format!("读取失败：{}", self.loads.error)
                        })
                        .child(self.button("retry-card-load", "重新读取", Action::Refresh, cx)),
                )
                .into_any_element();
        }
        if !self.loads.error.is_empty() {
            content = content.child(panel(cx).text_color(cx.theme().danger).child(format!(
                "资料读取失败，正在显示上次内容：{}",
                self.loads.error
            )));
        }
        if !self.data.error.is_empty() {
            content = content.child(panel(cx).text_color(cx.theme().danger).child(format!(
                "读取页面资料失败，正在显示上次内容：{}",
                self.data.error
            )));
        }
        match self.page.as_str() {
            "sentences" => return self.sentence_search_view(cx),
            "plan" => {
                content = content.child(self.study_plan_view(window, cx));
            }
            "flashcard" | "discover" => {
                content = self.flashcard_page_view(content, window, cx);
            }
            "video" => {
                content = self.video_page_view(content, window, cx);
            }
            "library" => {
                content = content.child(self.audio_library_view(window, cx));
            }
            "listening" => {
                content = content.child(self.audio_study(window, cx));
            }
            "speaking" => {
                content = content.child(self.speaking_library_view(window, cx)).child(
                    div()
                        .flex()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            self.button("record", "开始录音", Action::Record, cx)
                                .primary()
                                .disabled(self.recording.is_some()),
                        )
                        .child(
                            self.button("stop-record", "停止录音", Action::StopRecord, cx)
                                .disabled(self.recording.is_none()),
                        )
                        .child(self.button(
                            "pick-record",
                            "选择已有录音",
                            Action::Pick("recording".into()),
                            cx,
                        ))
                        .child(
                            self.button("score-record", "转写并对齐评分", Action::Score, cx)
                                .disabled(
                                    self.tasks.foreground.is_running()
                                        || self
                                            .value(crate::InputKey::Reference, cx)
                                            .trim()
                                            .is_empty(),
                                ),
                        ),
                );
                if let Some(path) = &self.recorded {
                    content = content.child(
                        path.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string(),
                    );
                }
                if !self.output.is_empty() {
                    content = content.child(
                        TextView::markdown("speaking-output", self.output.clone()).selectable(true),
                    );
                }
                for (i, record) in self.data.speaking.iter().enumerate() {
                    content = content.child(
                        panel(cx)
                            .child(format!(
                                "记录 {} · {:.0}%",
                                i + 1,
                                record["accuracy"].as_f64().unwrap_or(0.) * 100.
                            ))
                            .child(
                                TextView::markdown(
                                    SharedString::from(format!("speaking-record-{i}")),
                                    format!(
                                        "{}\n\n{}",
                                        record["reference"].as_str().unwrap_or(""),
                                        record["transcript"].as_str().unwrap_or("")
                                    ),
                                )
                                .selectable(true),
                            ),
                    );
                }
            }
            "writing" => {
                if let Some(view) = &self.writing {
                    content = content.child(view.clone());
                }
            }
            "pdf" => {
                content = content.child(self.document_view(window, cx));
            }
            "ocr" => {
                content = self.ocr_page_view(content, window, cx);
            }
            "saved" => {
                content = content.child(self.saved_cards_view(window, cx));
            }
            "stats" => {
                content = content.child(super::stats_ui::content(
                    self,
                    f32::from(window.viewport_size().width),
                    window,
                    cx,
                ))
            }
            "meditation" => {
                content = content
                    .child(self.meditation_view(cx))
                    .child(self.focus_training(window, cx));
            }
            "settings" => {
                content = content.child(self.settings_view(window, cx));
            }
            _ => {}
        }
        content.into_any_element()
    }

    fn start_or_pause_meditation(&mut self, cx: &mut Context<Self>) {
        if self.meditation.running {
            self.meditation.running = false;
            self.meditation.last_tick = None;
            if self.media.session.owner() == Some(&PlaybackOwner::Background) {
                self.media.player.set("pause", "yes");
            }
            cx.notify();
            return;
        }
        let fresh_start = self.meditation.completed
            || self.meditation.remaining_ms == 0
            || self.meditation.remaining_ms == self.meditation.preset_secs * 1000;
        if self.meditation.completed || self.meditation.remaining_ms == 0 {
            self.meditation.reset();
        }
        self.meditation.running = true;
        self.meditation.completed = false;
        self.meditation.last_tick = Some(Instant::now());
        if fresh_start {
            self.play_timer_chime(timer_chimes::Cue::Start);
        }
        if let Some(path) = self.meditation.bg_audio_path.clone()
            && path.is_file()
        {
            let loaded = self.media.session.owner() == Some(&PlaybackOwner::Background)
                && self.media.session.path.as_deref() == Some(path.as_path());
            if loaded {
                self.media.player.set("pause", "no");
            } else {
                self.media.open(
                    PlaybackOwner::Background,
                    path,
                    0.,
                    0.,
                    false,
                    PlaybackMode::Track,
                );
                self.media.player.set("loop-file", "inf");
            }
        }
        cx.notify();
    }

    fn reset_meditation(&mut self, cx: &mut Context<Self>) {
        self.meditation.reset();
        if self.media.session.owner() == Some(&PlaybackOwner::Background) {
            self.media.player.set("pause", "yes");
        }
        cx.notify();
    }

    fn toggle_meditation_bg_audio(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.meditation.bg_audio_path.clone() else {
            return;
        };
        if !path.is_file() {
            self.report_status(
                FeedbackKind::Error,
                self.ui_lang
                    .text(
                        "背景音乐文件不存在，请重新选择",
                        "El archivo de música de fondo no existe; elige otro",
                    )
                    .into(),
            );
            cx.notify();
            return;
        }
        let loaded = self.media.session.owner() == Some(&PlaybackOwner::Background)
            && self.media.session.path.as_deref() == Some(path.as_path());
        if loaded && !self.media.snapshot.paused && !self.media.snapshot.eof {
            self.media.player.set("pause", "yes");
        } else if loaded {
            self.media.player.set("pause", "no");
        } else {
            self.media.open(
                PlaybackOwner::Background,
                path,
                0.,
                0.,
                false,
                PlaybackMode::Track,
            );
            self.media.player.set("loop-file", "inf");
        }
        cx.notify();
    }

    fn clear_meditation_bg_audio(&mut self, cx: &mut Context<Self>) {
        self.meditation.bg_audio_path = None;
        let _ = self.lib.set_setting("meditation_bg_audio", "");
        if self.media.session.owner() == Some(&PlaybackOwner::Background) {
            self.media.player.set("pause", "yes");
        }
        cx.notify();
    }

    fn meditation_view(&self, cx: &Context<Self>) -> Div {
        let ui = self.ui_lang;
        let m = &self.meditation;
        let display_secs = m.remaining_ms.div_ceil(1000);
        let total_ms = (m.preset_secs * 1000).max(1);
        let overall_progress =
            ((total_ms.saturating_sub(m.remaining_ms)) as f32 / total_ms as f32).clamp(0.0, 1.0);
        let primary_label = if m.running {
            ui.text("暂停冥想", "Pausar")
        } else if m.is_mid_session() {
            ui.text("继续冥想", "Continuar")
        } else if m.completed {
            ui.text("再来一轮", "Repetir sesión")
        } else {
            ui.text("开始冥想", "Iniciar meditación")
        };
        let show_reset = m.running || m.is_mid_session() || m.completed;
        let (phase_zh, phase_es, phase_left, breath_progress) = m.breathing_phase();
        let phase_label = ui.text(phase_zh, phase_es);
        let bg_name = m
            .bg_audio_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        let bg_playing = m.bg_audio_path.as_deref().is_some_and(|path| {
            self.media.session.owner() == Some(&PlaybackOwner::Background)
                && self.media.session.path.as_deref() == Some(path)
                && !self.media.snapshot.paused
                && !self.media.snapshot.eof
        });
        let presets: [(u64, &str); 4] = [
            (3 * 60, ui.text("3 分钟", "3 min")),
            (5 * 60, ui.text("5 分钟", "5 min")),
            (10 * 60, ui.text("10 分钟", "10 min")),
            (15 * 60, ui.text("15 分钟", "15 min")),
        ];

        panel(cx)
            .items_center()
            .gap_4()
            .p_8()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .children(presets.into_iter().map(|(secs, label)| {
                        let active = m.preset_secs == secs;
                        Button::new(("meditation-preset", secs))
                            .small()
                            .outline()
                            .selected(active)
                            .disabled(m.running)
                            .label(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.meditation.set_preset(secs);
                                cx.notify();
                            }))
                    })),
            )
            .child(
                div()
                    .text_3xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(clock(display_secs as f64)),
            )
            .child(
                div()
                    .w(px(280.))
                    .max_w_full()
                    .h(px(6.))
                    .rounded_full()
                    .bg(cx.theme().muted)
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(cx.theme().primary)
                            .w(gpui::relative(overall_progress)),
                    ),
            )
            .child(if m.running && m.breathing_guide {
                div()
                    .w(px(320.))
                    .max_w_full()
                    .px_4()
                    .py_3()
                    .rounded_lg()
                    .bg(cx.theme().primary.opacity(0.08))
                    .border_1()
                    .border_color(cx.theme().primary.opacity(0.22))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().primary)
                            .child(format!("{phase_label} · {phase_left}s")),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(8.))
                            .rounded_full()
                            .bg(cx.theme().primary.opacity(0.14))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(cx.theme().primary.opacity(0.75))
                                    .w(gpui::relative(breath_progress.clamp(0.06, 1.0))),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text(
                                "吸气 4 秒 · 屏息 4 秒 · 缓慢呼气 6 秒",
                                "Inhala 4 s · Mantén 4 s · Exhala 6 s",
                            )),
                    )
                    .into_any_element()
            } else if m.completed {
                div()
                    .text_sm()
                    .text_color(cx.theme().primary)
                    .child(ui.text(
                        "本次冥想已完成 · 慢慢睁开眼睛，回到学习节奏",
                        "Sesión completada · Abre los ojos despacio y vuelve al estudio",
                    ))
                    .into_any_element()
            } else {
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "找一个舒服的坐姿，点击「开始冥想」，跟随呼吸节奏放松片刻",
                        "Adopta una postura cómoda y pulsa «Iniciar meditación» para relajarte",
                    ))
                    .into_any_element()
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(
                        Button::new("meditation-primary")
                            .primary()
                            .px_5()
                            .label(primary_label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_or_pause_meditation(cx);
                            })),
                    )
                    .when(show_reset, |row| {
                        row.child(
                            Button::new("meditation-reset")
                                .outline()
                                .label(ui.text("重置", "Reiniciar"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.reset_meditation(cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("meditation-breathing-toggle")
                            .outline()
                            .selected(m.breathing_guide)
                            .label(if m.breathing_guide {
                                ui.text("呼吸引导：开", "Guía de respiración: sí")
                            } else {
                                ui.text("呼吸引导：关", "Guía de respiración: no")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.meditation.breathing_guide = !this.meditation.breathing_guide;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .pt_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .when_some(bg_name, |row, name| {
                        row.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "{}{name}",
                                    ui.text("背景音乐：", "Música de fondo: ")
                                )),
                        )
                        .child(
                            Button::new("meditation-bg-toggle")
                                .small()
                                .outline()
                                .label(if bg_playing {
                                    ui.text("⏸ 暂停音乐", "⏸ Pausar")
                                } else {
                                    ui.text("▶ 试听音乐", "▶ Reproducir")
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_meditation_bg_audio(cx);
                                })),
                        )
                        .child(
                            Button::new("meditation-bg-clear")
                                .small()
                                .ghost()
                                .label(ui.text("清除", "Quitar"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.clear_meditation_bg_audio(cx);
                                })),
                        )
                    })
                    .child(self.button(
                        "background-sound",
                        if m.bg_audio_path.is_some() {
                            ui.text("更换背景音乐", "Cambiar música")
                        } else {
                            ui.text("选择本机背景音乐", "Elegir música de fondo")
                        },
                        Action::Pick("background".into()),
                        cx,
                    )),
            )
    }
}
