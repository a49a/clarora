//! Page router dispatching the active section to its page view module.
use super::*;

#[cfg(debug_assertions)]
fn plan_stats_probe_child(key: impl Into<String>) -> Option<AnyElement> {
    crate::probes::ui_smoke_probe::calendar_probe_marker(&key.into())
}

#[cfg(not(debug_assertions))]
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
        let mut content = div()
            .flex()
            .flex_col()
            .gap_5()
            .w_full()
            .when(self.page == "listening", |v| v.h_full().min_h_0());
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
            "sentences" => return self.sentence_search_view(window, cx),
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
            "skills" => content = content.child(self.knowledge_page(window, cx)),
            "meditation" => {
                content = content
                    .child(
                        panel(cx)
                            .items_center()
                            .p_10()
                            .child(div().text_3xl().child(clock(self.timer_seconds as f64)))
                            .child(if self.timer.awaiting_focus() {
                                "休息已结束，准备好后开始下一轮"
                            } else if self.timer.focus() {
                                "已专注时间"
                            } else {
                                "休息时间"
                            })
                            .child(div().text_sm().child(
                                "在顶部设置最低目标。达标后可继续学习，准备好时点击「结束本轮」。",
                            ))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("达标时轻响一声，计时继续。每轮结束后可记录疲劳。"),
                            )
                            .child(self.button(
                                "background-sound",
                                "选择本机背景音乐",
                                Action::Pick("background".into()),
                                cx,
                            )),
                    )
                    .child(self.focus_training(window, cx));
            }
            "settings" => {
                content = content.child(self.settings_view(window, cx));
            }
            _ => {}
        }
        content.into_any_element()
    }
}
