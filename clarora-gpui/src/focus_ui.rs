use super::*;

pub(super) const REFOCUS_MESSAGE: &str = "每次分神再回神都是对大脑的训练。";
const RECENT_POPOVER_NOTES: usize = 12;

/// Muted controls for the dark video-fullscreen focus bar. `selected` marks the
/// active toggle so the note button keeps a visible pressed state.
fn fullscreen_bar_variant(cx: &App, selected: bool) -> ButtonCustomVariant {
    let (color, foreground, _border, hover) = if selected {
        (0x2d4a3f, 0xe8efec, 0x6ab397, 0x345b4b)
    } else {
        (0x232f2b, 0xd8ddd9, 0x3a5248, 0x2d3d37)
    };
    ButtonCustomVariant::new(cx)
        .color(rgb(color).into())
        .foreground(rgb(foreground).into())
        .hover(rgb(hover).into())
        .active(rgb(0x345b4b).into())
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
        let note_label = if self.focus_note_open {
            "收起记录"
        } else {
            "分心想法记录"
        };
        if !self.focus_mode.active() {
            let timer = self.focus_mode_button(cx);
            if self.video.fullscreen || !self.timer.active_round() {
                return timer;
            }
            let note_button = self
                .button("focus-note-toggle", note_label, Action::FocusNoteToggle, cx)
                .with_size(gpui_component::Size::Medium)
                .h(px(34.))
                .px_3()
                .outline()
                .selected(self.focus_note_open)
                .tooltip("记录分心时的念头，计时继续");
            let distraction_button = self
                .focus_distraction_button("focus-distraction", cx)
                .with_size(gpui_component::Size::Medium)
                .h(px(34.))
                .px_3();
            #[cfg(feature = "probes")]
            let distraction_button =
                focus_mode_probe::wrap_control_bounds("focus-distraction", distraction_button);
            return div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(timer)
                .child(note_button)
                .child(distraction_button)
                .into_any_element();
        }
        let primary: Hsla = if self.video.fullscreen {
            rgb(0x6ab397).into()
        } else {
            cx.theme().primary
        };
        let mut row = div()
            .id("computer-focus-control")
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(
                div()
                    .id("computer-focus-status")
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .px_3()
                    .py_1()
                    .rounded_lg()
                    .border_1()
                    .border_color(primary.opacity(0.4))
                    .bg(primary.opacity(0.12))
                    .text_color(primary)
                    .tooltip(move |window, cx| {
                        Tooltip::new(format!(
                            "电脑专注中 · 按 {} 立即退出",
                            focus_mode_ui::EXIT_SHORTCUT
                        ))
                        .build(window, cx)
                    })
                    .child(if self.video.fullscreen {
                        format!("电脑专注中 · {} 退出", focus_mode_ui::EXIT_SHORTCUT)
                    } else {
                        format!("电脑专注 {}", clock(self.timer_seconds as f64))
                    }),
            );
        if !self.video.fullscreen {
            let note_button = self
                .button(
                    "computer-focus-note-toggle",
                    note_label,
                    Action::FocusNoteToggle,
                    cx,
                )
                .with_size(gpui_component::Size::Medium)
                .h(px(34.))
                .px_3()
                .outline()
                .selected(self.focus_note_open)
                .tooltip("电脑专注中随时记录、查看或编辑想法");
            let distraction_button = self
                .focus_distraction_button("computer-focus-distraction", cx)
                .with_size(gpui_component::Size::Medium)
                .h(px(34.))
                .px_3();
            #[cfg(feature = "probes")]
            let note_el =
                focus_mode_probe::wrap_control_bounds("computer-focus-note-toggle", note_button);
            #[cfg(not(feature = "probes"))]
            let note_el = note_button;
            #[cfg(feature = "probes")]
            let distraction_el = focus_mode_probe::wrap_control_bounds(
                "computer-focus-distraction",
                distraction_button,
            );
            #[cfg(not(feature = "probes"))]
            let distraction_el = distraction_button;
            row = row.child(note_el).child(distraction_el).when(
                self.timer.goal_met(focus_timer::now_ms()),
                |row| {
                    row.child(
                        self.button("computer-focus-finish", "结束本轮", Action::FocusFinish, cx)
                            .outline(),
                    )
                },
            );
        }
        row.child(self.focus_mode_button(cx)).into_any_element()
    }

    fn focus_distraction_button(&self, id: &'static str, cx: &Context<Self>) -> Button {
        let count = self.timer.distractions();
        let label = if count == 0 {
            "分心 +1".into()
        } else {
            format!("分心 {count} +1")
        };
        self.button(id, label, Action::FocusDistraction, cx)
            .outline()
            .tooltip("记录一次分心 +1")
    }

    pub(super) fn focus_pending_review(&self, cx: &Context<Self>) -> Option<AnyElement> {
        self.timer
            .recent()
            .first()
            .filter(|round| round.review_pending)
            .map(|round| {
                div()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(self.focus_review(round, true, cx))
                    .into_any_element()
            })
    }

    pub(super) fn focus_timer_bar(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fullscreen = self.video.fullscreen;
        let compact = window.viewport_size().width < px(900.);
        let foreground = if fullscreen {
            rgb(0xd8ddd9).into()
        } else {
            cx.theme().foreground
        };
        let primary = if fullscreen {
            rgb(0x6ab397).into()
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
        let inline_hint =
            show_refocus_hint && fullscreen && window.viewport_size().width >= px(1080.);
        let second_row_hint = show_refocus_hint && !inline_hint;
        let bar_button = |selected: bool| fullscreen_bar_variant(cx, selected);
        let mut controls = div()
            .flex_1()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .min_w_0()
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
            );
        controls = if self.timer.focus() && !compact {
            controls.child(div().text_xs().child(format!(
                "最低目标 {} 分钟 · {status}",
                self.timer.goal_seconds() / 60
            )))
        } else {
            controls.child(div().text_xs().child(status))
        };
        controls = controls
            .when(self.timer.active_round(), |row| {
                row.child(
                    self.button("focus-finish-round", "结束本轮", Action::FocusFinish, cx)
                        .outline()
                        .h(px(32.))
                        .when(fullscreen, |button| button.custom(bar_button(false))),
                )
            })
            .child({
                let btn = self
                    .button(
                        "focus-note-toggle",
                        if self.focus_note_open {
                            "收起记录"
                        } else {
                            "分心想法记录"
                        },
                        Action::FocusNoteToggle,
                        cx,
                    )
                    .outline()
                    .h(px(32.))
                    .when(fullscreen, |button| {
                        button.custom(bar_button(self.focus_note_open))
                    })
                    .selected(self.focus_note_open)
                    .tooltip("随时记录、查看或编辑分心想法记录；内容和来源都保存在本机");
                #[cfg(feature = "probes")]
                {
                    focus_mode_probe::wrap_control_bounds("focus-note-toggle", btn)
                }
                #[cfg(not(feature = "probes"))]
                {
                    btn
                }
            })
            .when(self.timer.active_round(), |row| {
                let button = self
                    .focus_distraction_button("focus-distraction", cx)
                    .h(px(32.))
                    .when(fullscreen, |button| button.custom(bar_button(false)));
                #[cfg(feature = "probes")]
                let button = focus_mode_probe::wrap_control_bounds("focus-distraction", button);
                row.child(button)
            });
        let row = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(controls)
            .when(inline_hint, |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_xs()
                        .text_color(hint_color)
                        .child(REFOCUS_MESSAGE),
                )
            });
        div()
            .id("global-focus-timer")
            .w_full()
            .max_w_full()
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
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut notes = div()
            .id("focus-recent-notes")
            .flex()
            .flex_col()
            .gap_2()
            .max_h(px(220.))
            .overflow_y_scroll();
        for note in self.focus_notes.iter().take(RECENT_POPOVER_NOTES) {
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
                    .when(!note.body.trim().is_empty(), |card| {
                        card.child({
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
                                    div()
                                        .text_sm()
                                        .line_height(relative(1.5))
                                        .text_color(cx.theme().foreground)
                                        .child(note.body.clone()),
                                )
                        })
                    })
                    .when(!note.images.is_empty(), |card| {
                        card.child(self.focus_note_image_strip("focus-recent-image", note, cx))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                self.button(
                                    format!("focus-recent-edit-{}", note.id),
                                    "编辑",
                                    Action::FocusNoteEdit(note.id.clone()),
                                    cx,
                                )
                                .small()
                                .outline()
                                .selected(
                                    self.focus_note_editing.as_deref() == Some(note.id.as_str()),
                                )
                                .disabled(
                                    self.focus_note_editing
                                        .as_deref()
                                        .is_some_and(|editing| editing != note.id),
                                ),
                            )
                            .child(
                                self.button(
                                    format!("focus-recent-copy-{}", note.id),
                                    "复制",
                                    Action::CopySelection(note.body.clone()),
                                    cx,
                                )
                                .small()
                                .outline()
                                .disabled(note.body.trim().is_empty()),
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
        if self.focus_notes.len() > RECENT_POPOVER_NOTES {
            let total = self.focus_notes.len();
            notes = notes.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("仅显示最近 {RECENT_POPOVER_NOTES} 条")),
                    )
                    .child(
                        self.button(
                            "focus-notes-view-all",
                            format!("查看全部 {total} 条 →"),
                            Action::FocusNotesAll,
                            cx,
                        )
                        .ghost()
                        .small(),
                    ),
            );
        }
        let editing = self.focus_note_editing.is_some();
        let input_key = if editing {
            crate::InputKey::FocusNoteEdit
        } else {
            crate::InputKey::FocusNote
        };
        let body = self.value(input_key, cx);
        let length = body.chars().count();
        let over_limit = length > focus_notes::MAX_CHARS;
        let images = self.focus_note_editor_images();
        let at_image_limit = images.len() >= focus_notes::MAX_IMAGES;
        let mut drafts = div().flex().items_start().gap_2().flex_wrap();
        for (index, draft) in images.iter().enumerate() {
            drafts = drafts.child(self.focus_note_draft_tile(index, draft.thumb(), cx));
        }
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
            .when(editing, |editor| {
                editor.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("正在编辑想法"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("保存后保留原记录时间"),
                        ),
                )
            })
            .child(Textarea::new(self.inputs.textarea(input_key)).h(px(84.)))
            .when(!images.is_empty(), |editor| editor.child(drafts))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        self.button(
                            if editing {
                                "focus-note-edit-paste-image"
                            } else {
                                "focus-note-paste-image"
                            },
                            "粘贴截图",
                            Action::FocusNotePasteImage,
                            cx,
                        )
                        .small()
                        .ghost()
                        .disabled(at_image_limit),
                    )
                    .child(
                        self.button(
                            if editing {
                                "focus-note-edit-add-image"
                            } else {
                                "focus-note-add-image"
                            },
                            "添加图片",
                            Action::Pick("focus-note-image".into()),
                            cx,
                        )
                        .small()
                        .ghost()
                        .disabled(at_image_limit),
                    )
                    .child(
                        self.button(
                            if editing {
                                "focus-note-edit-save"
                            } else {
                                "focus-note-save"
                            },
                            if editing { "保存修改" } else { "保存想法" },
                            Action::FocusNoteSave,
                            cx,
                        )
                        .primary()
                        .disabled((body.trim().is_empty() && images.is_empty()) || over_limit),
                    )
                    .when(editing, |row| {
                        row.child(
                            self.button(
                                "focus-note-edit-cancel",
                                "取消编辑",
                                Action::FocusNoteEditCancel,
                                cx,
                            )
                            .outline(),
                        )
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(if over_limit {
                                cx.theme().danger
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(format!("{length} / {}", focus_notes::MAX_CHARS)),
                    )
                    .child(
                        self.button("focus-note-close", "收起", Action::FocusNoteToggle, cx)
                            .outline(),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("最多 4 张图片，单张不超过 15 MB；保存后可在「冥想放松 → 分心想法记录」查看"),
                    ),
            )
            .when(!self.focus_notes.is_empty(), |view| {
                view.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("最近记录 · 双击文字可复制，点击图片放大或右键复制"),
                )
                .child(notes)
            })
            .capture_action::<gpui_component::input::Paste>(cx.listener(
                |this, _: &gpui_component::input::Paste, window, cx| {
                    if this.focus_note_clipboard_has_image(cx) {
                        this.handle(Action::FocusNotePasteImage, window, cx);
                        cx.stop_propagation();
                    }
                },
            ))
            .into_any_element()
    }

    fn focus_note_draft_tile(
        &self,
        index: usize,
        thumb: Option<std::sync::Arc<RenderImage>>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut tile = div()
            .id(("focus-note-draft-image", index))
            .relative()
            .w(px(56.))
            .h(px(56.))
            .rounded_md()
            .overflow_hidden()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().muted);
        tile = match thumb {
            Some(image) => tile.child(img(image).size_full().object_fit(ObjectFit::Cover)),
            None => tile.child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("图片缺失"),
            ),
        };
        tile.child(
            div()
                .id(("focus-note-draft-remove", index))
                .absolute()
                .top(px(1.))
                .right(px(1.))
                .size(px(18.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(cx.theme().background.opacity(0.92))
                .text_color(cx.theme().foreground)
                .cursor_pointer()
                .text_xs()
                .child("×")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.handle(Action::FocusNoteRemoveImage(index), window, cx);
                        cx.notify();
                    }),
                ),
        )
        .into_any_element()
    }

    fn focus_note_image_strip(
        &self,
        prefix: &'static str,
        note: &focus_notes::Note,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut strip = div().flex().items_center().gap_2().flex_wrap();
        for (index, stored) in note.images.iter().enumerate() {
            let thumb = self.focus_note_thumbnail(stored);
            let target = stored.clone();
            let copy_target = stored.clone();
            let mut tile = div()
                .id((SharedString::from(format!("{prefix}-{}", note.id)), index))
                .w(px(56.))
                .h(px(56.))
                .rounded_md()
                .overflow_hidden()
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().muted)
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.handle(Action::FocusNotePreview(target.clone()), window, cx);
                    }),
                )
                // Right click copies in one step; the overlay stays untouched so
                // trained users skip the preview entirely.
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, window, cx| {
                        this.handle(Action::FocusNoteCopyImage(copy_target.clone()), window, cx);
                    }),
                );
            tile = match thumb {
                Some(image) => tile.child(img(image).size_full().object_fit(ObjectFit::Cover)),
                None => tile.child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("图片缺失"),
                ),
            };
            strip = strip.child(tile);
        }
        strip.into_any_element()
    }

    /// After a restore reloads `focus_notes`, keep an edit draft only while its
    /// note and retained images still exist; otherwise drop the stale edit so it
    /// cannot block closing or leave other edit buttons disabled.
    pub(crate) fn reconcile_focus_note_edit_after_reload(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_note_thumbs.borrow_mut().clear();
        self.focus_note_preview = None;
        let had_edit = self.focus_note_editing.is_some();
        let valid = self.focus_note_editing.as_deref().is_some_and(|id| {
            self.focus_notes
                .iter()
                .find(|note| note.id == id)
                .is_some_and(|note| {
                    self.focus_note_edit_images.iter().all(|draft| match draft {
                        app_state::FocusNoteDraftImage::Stored { stored, .. } => {
                            note.images.contains(stored)
                        }
                        app_state::FocusNoteDraftImage::New { .. } => true,
                    })
                })
        });
        if !valid {
            self.focus_note_editing = None;
            self.focus_note_edit_images.clear();
            if had_edit {
                self.set(crate::InputKey::FocusNoteEdit, "", window, cx);
                window.focus(&self.focus, cx);
            }
        }
    }

    pub(crate) fn apply_focus_note_deleted(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_notes.retain(|note| note.id != id);
        self.focus_note_thumbs.borrow_mut().clear();
        if self.focus_note_editing.as_deref() == Some(id) {
            self.focus_note_editing = None;
            self.focus_note_edit_images.clear();
            self.focus_note_preview = None;
            self.set(crate::InputKey::FocusNoteEdit, "", window, cx);
            window.focus(&self.focus, cx);
        }
    }

    pub(crate) fn focus_note_thumbnail(&self, stored: &str) -> Option<std::sync::Arc<RenderImage>> {
        if let Some(cached) = self.focus_note_thumbs.borrow().get(stored) {
            return cached.clone();
        }
        let image = focus_notes::render_stored(&self.lib, stored, Some(160)).ok();
        self.focus_note_thumbs
            .borrow_mut()
            .insert(stored.to_owned(), image.clone());
        image
    }

    pub(crate) fn focus_note_editor_images(&self) -> &[app_state::FocusNoteDraftImage] {
        if self.focus_note_editing.is_some() {
            &self.focus_note_edit_images
        } else {
            &self.focus_note_images
        }
    }

    pub(crate) fn focus_note_editor_images_mut(
        &mut self,
    ) -> &mut Vec<app_state::FocusNoteDraftImage> {
        if self.focus_note_editing.is_some() {
            &mut self.focus_note_edit_images
        } else {
            &mut self.focus_note_images
        }
    }

    pub(crate) fn add_focus_note_image(&mut self, image: focus_notes::PreparedImage) -> Result<()> {
        ensure!(
            self.focus_note_editor_images().len() < focus_notes::MAX_IMAGES,
            "单条想法最多附加 4 张图片"
        );
        let thumb = focus_notes::thumbnail(&image.bytes).ok();
        self.focus_note_editor_images_mut()
            .push(app_state::FocusNoteDraftImage::New { image, thumb });
        Ok(())
    }

    pub(super) fn focus_note_preview_overlay(&self, cx: &Context<Self>) -> AnyElement {
        let Some(preview) = &self.focus_note_preview else {
            return div().into_any_element();
        };
        div()
            .id("focus-note-preview")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x050807e6))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.handle(Action::FocusNotePreviewClose, window, cx);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    this.copy_focus_note_preview(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(
                img(preview.image.clone())
                    .max_w(relative(0.92))
                    .max_h(relative(0.92))
                    .object_fit(ObjectFit::Contain),
            )
            .child(
                div()
                    .absolute()
                    .top(px(16.))
                    .right(px(16.))
                    .flex()
                    .items_center()
                    .gap_3()
                    // Copying must not reach the preview backdrop's close
                    // handler, which fires on any click.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    )
                    .child(
                        self.button(
                            "focus-note-preview-copy",
                            "复制图片",
                            Action::FocusNoteCopyImage(preview.stored.clone()),
                            cx,
                        )
                        .primary(),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0xe8efec))
                            .child("右键复制图片 · 点击背景或按 Esc 关闭"),
                    ),
            )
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
                        "收起记录"
                    } else {
                        "分心想法记录"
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
        _window: &mut Window,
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
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("分心想法记录"),
            );
        if self.focus_notes.is_empty() {
            notes = notes.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("专注时点顶部「分心想法记录」，临时的念头、疑问和待办会保存在这里。"),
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
                            .when(!note.body.trim().is_empty(), |card| {
                                card.child({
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
                                            div()
                                                .text_sm()
                                                .line_height(relative(1.5))
                                                .text_color(cx.theme().foreground)
                                                .child(note.body.clone()),
                                        )
                                })
                            })
                            .when(!note.images.is_empty(), |card| {
                                card.child(self.focus_note_image_strip(
                                    "focus-stats-image",
                                    note,
                                    cx,
                                ))
                            }),
                    )
                    .child(
                        self.button(
                            format!("focus-note-edit-{i}"),
                            "编辑",
                            Action::FocusNoteEdit(note.id.clone()),
                            cx,
                        )
                        .small()
                        .outline()
                        .selected(self.focus_note_editing.as_deref() == Some(note.id.as_str()))
                        .disabled(
                            self.focus_note_editing
                                .as_deref()
                                .is_some_and(|editing| editing != note.id),
                        ),
                    )
                    .child(
                        self.button(
                            format!("focus-note-copy-{i}"),
                            "复制",
                            Action::CopySelection(note.body.clone()),
                            cx,
                        )
                        .small()
                        .outline()
                        .disabled(note.body.trim().is_empty()),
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
