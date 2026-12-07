use super::*;

pub(super) const REFOCUS_MESSAGE: &str = "每次分神再回神都是对大脑的训练。";

fn note_html(text: &str) -> SharedString {
    SharedString::from(format!(
        "<p>{}</p>",
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('\n', "<br/>")
    ))
}

impl AppView {
    pub(super) fn focus_control_label(&self) -> &'static str {
        if self.focus_mode.active() {
            "紧急结束"
        } else if self.timer.awaiting_focus() {
            "开始下一轮专注"
        } else if self.timer.is_running() {
            if self.timer.focus() {
                "暂停专注"
            } else {
                "暂停休息"
            }
        } else if self.timer.paused() {
            if self.timer.focus() {
                "继续专注"
            } else {
                "继续休息"
            }
        } else {
            "开始专注"
        }
    }

    pub(super) fn focus_control_primary_action(&self) -> Action {
        if self.focus_mode.active() {
            Action::FocusEmergency
        } else {
            Action::TimerPause
        }
    }

    pub(super) fn computer_focus_control(&self, cx: &Context<Self>) -> AnyElement {
        if !self.focus_mode.active() {
            return self.focus_mode_button(cx);
        }
        let primary: Hsla = if self.video.fullscreen {
            rgb(0x7dd8b5).into()
        } else {
            cx.theme().primary
        };
        div()
            .id("computer-focus-control")
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .px_3()
                    .py_1()
                    .rounded_lg()
                    .border_1()
                    .border_color(primary.opacity(0.4))
                    .bg(primary.opacity(0.12))
                    .text_color(primary)
                    .child(format!(
                        "电脑专注中 · {} 退出",
                        focus_mode_ui::EXIT_SHORTCUT
                    )),
            )
            .child(self.focus_mode_button(cx))
            .into_any_element()
    }

    pub(super) fn focus_timer_bar(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fullscreen = self.video.fullscreen;
        let compact = window.viewport_size().width < px(900.);
        let foreground = if fullscreen {
            rgb(0xe8f0eb).into()
        } else {
            cx.theme().foreground
        };
        let primary = if fullscreen {
            rgb(0x7dd8b5).into()
        } else {
            cx.theme().primary
        };
        let reached = self.timer.goal_met(focus_timer::now_ms());
        let status = if self.timer.awaiting_focus() {
            "休息已结束，等待开始"
        } else if reached {
            if self.timer.paused() {
                "已达标 · 已暂停"
            } else {
                "已达标 · 自由延长"
            }
        } else if self.timer.is_running() {
            "进行中"
        } else if self.timer.paused() {
            "已暂停"
        } else {
            "待开始"
        };
        let pending_review = self.timer.recent().first().filter(|r| r.review_pending);
        let show_refocus_hint =
            self.timer.active_round() && self.timer.is_running() && pending_review.is_none();
        let hint_color: Hsla = if fullscreen {
            rgb(0x9cb0a7).into()
        } else {
            cx.theme().muted_foreground
        };
        let inline_hint = show_refocus_hint && fullscreen && !compact;
        let second_row_hint = show_refocus_hint && !inline_hint;
        let row = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(design::icon("meditation", primary))
            .child(div().text_sm().child(if self.timer.focus() {
                "已专注"
            } else {
                "休息剩余"
            }))
            .child(
                div()
                    .min_w(px(54.))
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(primary)
                    .child(clock(self.timer_seconds as f64)),
            )
            .when(self.timer.focus() && !compact, |row| {
                row.child(
                    div()
                        .text_xs()
                        .child(format!("最低目标 {} 分钟", self.timer.goal_seconds() / 60)),
                )
            })
            .child(div().text_xs().child(status))
            .when(self.timer.active_round(), |row| {
                row.child(
                    self.button("focus-finish-round", "结束本轮", Action::FocusFinish, cx)
                        .outline(),
                )
            })
            .child(
                self.button(
                    "focus-note-toggle",
                    if self.focus_note_open {
                        "收起想法"
                    } else {
                        "想法"
                    },
                    Action::FocusNoteToggle,
                    cx,
                )
                .outline()
                .selected(self.focus_note_open)
                .tooltip("随时记录或查看专注想法；内容和来源都保存在本机"),
            )
            .when(self.timer.active_round(), |row| {
                row.child(self.surface_menu(
                    "focus-more",
                    format!("更多 · 分心 {}", self.timer.distractions()),
                    vec![(
                        "记录一次分心 +1".into(),
                        Action::FocusDistraction,
                        false,
                        !self.timer.active_round(),
                    )],
                    cx,
                ))
            })
            .when(inline_hint, |row| {
                row.child(
                    div()
                        .ml_auto()
                        .min_w_0()
                        .text_xs()
                        .text_color(hint_color)
                        .child(REFOCUS_MESSAGE),
                )
            });
        div()
            .id("global-focus-timer")
            .relative()
            .flex_shrink_0()
            .min_w_0()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(if fullscreen {
                rgb(0x30463d).into()
            } else {
                cx.theme().border
            })
            .bg(if fullscreen {
                rgb(0x171f1c).into()
            } else {
                cx.theme().background
            })
            .text_color(foreground)
            .flex()
            .flex_col()
            .gap_2()
            .child(row)
            .when(second_row_hint, |bar| {
                bar.child(
                    div()
                        .id("focus-refocus-message")
                        .w_full()
                        .min_w_0()
                        .when(!compact && !fullscreen, |el| el.pl(px(26.)))
                        .text_xs()
                        .line_height(relative(1.35))
                        .text_color(hint_color)
                        .child(REFOCUS_MESSAGE),
                )
            })
            .when_some(pending_review, |bar, round| {
                bar.child(self.focus_review(round, true, cx))
            })
            .into_any_element()
    }

    pub(super) fn focus_note_editor(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut notes = div()
            .id("focus-recent-notes")
            .flex()
            .flex_col()
            .gap_2()
            .max_h(px(220.))
            .overflow_y_scroll();
        for note in self.focus_notes.iter() {
            let time = chrono::DateTime::from_timestamp_millis(note.created_ms as i64)
                .map(|date| {
                    date.with_timezone(&chrono::Local)
                        .format("%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            notes = notes.child(
                div()
                    .border_l_2()
                    .border_color(cx.theme().primary.opacity(0.5))
                    .pl_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(time),
                    )
                    .child({
                        let body = note.body.clone();
                        div()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                    if event.click_count == 2 {
                                        this.handle(
                                            Action::CopySelection(body.clone()),
                                            window,
                                            cx,
                                        );
                                    }
                                }),
                            )
                            .child(
                                TextView::html(
                                    SharedString::from(format!("focus-recent-note-{}", note.id)),
                                    note_html(&note.body),
                                    window,
                                    cx,
                                )
                                .selectable(true),
                            )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                self.button(
                                    format!("focus-recent-copy-{}", note.id),
                                    "复制",
                                    Action::CopySelection(note.body.clone()),
                                    cx,
                                )
                                .small()
                                .outline(),
                            )
                            .child(
                                self.button(
                                    format!("focus-recent-delete-{}", note.id),
                                    "删除",
                                    Action::FocusNoteDelete(note.id.clone()),
                                    cx,
                                )
                                .small()
                                .outline(),
                            ),
                    ),
            );
        }
        let body = self.value(crate::InputKey::FocusNote, cx);
        let length = body.chars().count();
        let over_limit = length > focus_notes::MAX_CHARS;
        div()
            .id("focus-note-editor")
            .w_full()
            .max_h(px(520.))
            .overflow_y_scroll()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .shadow_lg()
            .flex()
            .flex_col()
            .gap_2()
            .child(Input::new(&self.inputs[crate::InputKey::FocusNote]).h(px(84.)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        self.button("focus-note-save", "保存想法", Action::FocusNoteSave, cx)
                            .primary()
                            .disabled(body.trim().is_empty() || over_limit),
                    )
                    .child(div().text_xs().text_color(if over_limit {
                        cx.theme().danger
                    } else {
                        cx.theme().muted_foreground
                    }).child(format!("{length} / {}", focus_notes::MAX_CHARS)))
                    .child(
                        self.button("focus-note-close", "收起", Action::FocusNoteToggle, cx)
                            .outline(),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("保存后可在「统计 → 专注训练」查看；未保存内容会在关闭应用时自动收录"),
                    ),
            )
            .when(!self.focus_notes.is_empty(), |view| {
                view.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("最近记录 · 双击整条想法可复制"),
                )
                .child(notes)
            })
            .into_any_element()
    }

    pub(super) fn focus_note_overlay(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compact = window.viewport_size().width < px(900.);
        let left = if compact || self.video.fullscreen {
            px(16.)
        } else {
            px(248.)
        };
        div()
            .absolute()
            .occlude()
            .top(px(104.))
            .left(left)
            .when(compact, |view| view.right(px(16.)))
            .when(!compact, |view| view.w(px(460.)))
            .child(self.focus_note_editor(window, cx))
            .into_any_element()
    }

    fn focus_review(
        &self,
        round: &focus_timer::Round,
        prompt: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut row = div()
            .id(if prompt {
                "focus-review-prompt"
            } else {
                "focus-review-history"
            })
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(div().text_sm().child(if prompt {
                format!(
                    "本轮 {} · 分心 {} 次 · 现在感觉如何？",
                    clock((round.actual_ms / 1000) as f64),
                    round.distractions
                )
            } else {
                "补记本轮疲劳".into()
            }));
        for (level, label) in [(1, "轻松"), (2, "一般"), (3, "疲劳")] {
            row = row.child(
                self.button(
                    format!("focus-fatigue-{level}"),
                    label,
                    Action::FocusReview(round.id.clone(), Some(level)),
                    cx,
                )
                .outline(),
            );
        }
        row.when(prompt, |row| {
            row.child(
                self.button(
                    "focus-review-note",
                    if self.focus_note_open {
                        "收起想法"
                    } else {
                        "补记想法"
                    },
                    Action::FocusNoteToggle,
                    cx,
                )
                .outline(),
            )
            .child(
                self.button(
                    "focus-review-later",
                    "稍后评价",
                    Action::FocusReview(round.id.clone(), None),
                    cx,
                )
                .ghost(),
            )
        })
        .into_any_element()
    }

    pub(super) fn focus_advice(&self) -> String {
        let minutes = self.timer.goal_seconds() / 60;
        match self.timer.recommendation() {
            focus_timer::Recommendation::NeedMore => format!(
                "记录 3 轮以 {minutes} 分钟为目标的专注，并评价每轮的疲劳程度，就能看到建议。"
            ),
            focus_timer::Recommendation::Stay => {
                format!("建议继续练习 {minutes} 分钟，先找到能稳定达标、较少分心的节奏。")
            }
            focus_timer::Recommendation::IncreaseTo(seconds) => format!(
                "最近 3 轮都达到了 {minutes} 分钟、每轮分心至多 1 次且感觉轻松。可以试试 {} 分钟。",
                seconds / 60
            ),
            focus_timer::Recommendation::AtMaximum => {
                "当前已是最高目标档位，可根据本轮感觉调整节奏。".into()
            }
        }
    }

    pub(super) fn focus_training(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut view = panel(cx)
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("专注训练"),
            )
            .child(div().text_sm().child(self.focus_advice()));
        if let focus_timer::Recommendation::IncreaseTo(seconds) = self.timer.recommendation() {
            view = view.child(
                div().child(
                    self.button(
                        "focus-apply-suggestion",
                        format!("采用 {} 分钟目标", seconds / 60),
                        Action::Timer(seconds),
                        cx,
                    )
                    .outline()
                    .disabled(self.timer.active_round()),
                ),
            );
        }
        for (i, round) in self.timer.recent().iter().enumerate() {
            let date = chrono::DateTime::from_timestamp_millis(round.ended_ms as i64)
                .map(|date| {
                    date.with_timezone(&chrono::Local)
                        .format("%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            let fatigue = match round.fatigue {
                Some(1) => "轻松",
                Some(2) => "一般",
                Some(3) => "疲劳",
                _ => "未评价",
            };
            let interval = if round.distractions == 0 {
                "本轮无分心".to_string()
            } else {
                format!(
                    "每 {:.1} 分钟分心一次",
                    (round.actual_ms as f64 / 60_000.) / round.distractions as f64
                )
            };
            view = view.child(
                div()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .pt_2()
                    .text_sm()
                    .child(format!(
                        "{date} · 实际 {} / 目标 {} 分钟 · 分心 {} 次 · {interval} · {fatigue}",
                        clock((round.actual_ms / 1000) as f64),
                        round.goal_ms / 60_000,
                        round.distractions
                    ))
                    .when(
                        i == 0 && round.fatigue.is_none() && !round.review_pending,
                        |row| row.child(self.focus_review(round, false, cx)),
                    ),
            );
        }
        let mut notes = div()
            .id("focus-notes-history")
            .flex()
            .flex_col()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("专注想法"));
        if self.focus_notes.is_empty() {
            notes = notes.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("专注时点顶部「记想法」，临时的念头、疑问和待办会保存在这里。"),
            );
        }
        for (i, note) in self.focus_notes.iter().enumerate() {
            let time = chrono::DateTime::from_timestamp_millis(note.created_ms as i64)
                .map(|date| {
                    date.with_timezone(&chrono::Local)
                        .format("%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            notes = notes.child(
                div()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .pt_2()
                    .flex()
                    .items_start()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(time),
                            )
                            .child({
                                let body = note.body.clone();
                                div()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(
                                            move |this, event: &MouseDownEvent, window, cx| {
                                                if event.click_count == 2 {
                                                    this.handle(
                                                        Action::CopySelection(body.clone()),
                                                        window,
                                                        cx,
                                                    );
                                                }
                                            },
                                        ),
                                    )
                                    .child(
                                        TextView::html(
                                            SharedString::from(format!(
                                                "focus-note-body-{}",
                                                note.id
                                            )),
                                            note_html(&note.body),
                                            window,
                                            cx,
                                        )
                                        .selectable(true),
                                    )
                            }),
                    )
                    .child(
                        self.button(
                            format!("focus-note-copy-{i}"),
                            "复制",
                            Action::CopySelection(note.body.clone()),
                            cx,
                        )
                        .small()
                        .outline(),
                    )
                    .child(
                        self.button(
                            format!("focus-note-delete-{i}"),
                            "删除",
                            Action::FocusNoteDelete(note.id.clone()),
                            cx,
                        )
                        .small()
                        .outline(),
                    ),
            );
        }
        view.child(notes)
    }
}
