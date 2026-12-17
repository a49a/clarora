//! Page router dispatching the active section to its page view module.
use super::*;

impl AppView {
    pub(super) fn content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mut content = div()
            .flex()
            .flex_col()
            .gap_5()
            .w_full()
            .when(self.page == "listening", |v| v.h_full().min_h_0());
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
            "skills" => content = content.child(self.learning_skill_page(window, cx)),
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
