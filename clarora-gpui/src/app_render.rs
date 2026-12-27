//! Top-level window shell layout, global shortcut bindings, and overlay hosting.
use super::*;

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = self.flush_card_notes_scroll(window, cx);
        #[cfg(debug_assertions)]
        self.capture_chatgpt_settings_layouts(window, cx);
        let mut images = Vec::new();
        let active_video_frame = self
            .video_frame_path()
            .and_then(|_| self.media.snapshot.frame.clone());
        let active_video_frame_id = active_video_frame.as_ref().map(|frame| frame.id);
        if active_video_frame_id != self.last_synced_video_frame_id {
            self.last_synced_video_frame_id = active_video_frame_id;
            self.video_frame_surface.update(cx, |surface, cx| {
                surface.set_frame(active_video_frame, false, cx);
            });
        }
        if self.page == "pdf" {
            if let Some(reading) = &self.reading.ebook_reading {
                images.extend(reading.images.values().cloned());
            } else {
                images.extend(self.reading.pdf_image.clone());
            }
        }
        images.extend(
            self.focus_note_images
                .iter()
                .chain(self.focus_note_edit_images.iter())
                .filter_map(|draft| draft.thumb()),
        );
        images.extend(
            self.focus_note_preview
                .iter()
                .map(|preview| preview.image.clone()),
        );
        images.extend(self.focus_note_thumbs.borrow().values().flatten().cloned());
        self.rendered_images.retain(images, window, cx);
        if self.page == "video" && !self.video.fullscreen {
            // VideoStudyPanel is cached across 30-60 FPS video frames and owns
            // clearing Surface::Video when it actually re-renders.
            self.subtitle_text.borrow_mut().begin_non_video_frame();
        } else {
            self.subtitle_text.borrow_mut().begin_frame();
        }
        let ui = self.ui_lang;
        let (title, subtitle) = if self.page == "assistant" {
            ("Clarora", "")
        } else if matches!(self.page.as_str(), "plan" | "stats") {
            (
                ui.text("计划与统计", "Plan y estadísticas"),
                ui.page(&self.page).1,
            )
        } else {
            ui.page(&self.page)
        };
        let beta = matches!(self.page.as_str(), "ocr" | "saved");
        if self.video.fullscreen {
            if window.is_fullscreen() {
                if !self.video.fullscreen_seen && !window.has_active_dialog(cx) {
                    window.focus(&self.focus, cx);
                }
                self.video.fullscreen_seen = true;
            } else if self.video.fullscreen_seen {
                // The user may exit through the native window controls.
                self.video.fullscreen = false;
                self.video.fullscreen_owned = false;
                self.video.fullscreen_seen = false;
            }
        }
        let fullscreen = self.video.fullscreen && self.page == "video";
        let nav_width = if !fullscreen && self.navigation_open {
            224.
        } else {
            0.
        };
        let available = (f32::from(window.viewport_size().width) - nav_width - 32.).max(0.);
        let minimum_content = if matches!(self.page.as_str(), "video" | "listening") {
            760.
        } else {
            620.
        };
        // The slide animates the container around a fixed-width panel, so the
        // panel's own layout never changes between frames.
        let single_width = clarora_gpui::assistant::column_width(
            available,
            minimum_content,
            self.assistant.width_mode,
        );
        let assistant_target_width = if self.assistant_compare_layout_active() {
            clarora_gpui::assistant::comparison_panel_width(single_width)
        } else {
            single_width
        };
        let assistant_embedded_target = clarora_gpui::assistant::side_by_side(
            available,
            minimum_content,
            assistant_target_width,
            self.assistant.width_mode,
        );
        let assistant_progress = self
            .assistant
            .slide_progress(self.assistant_open, Instant::now());
        if self.assistant.slide.is_some() {
            window.request_animation_frame();
        }
        // Responsive consumers see the slot the panel visually occupies. The
        // settled logical embedded/columns flags below stay unchanged.
        let assistant_mounted = self.assistant_open || assistant_progress > 0.;
        self.assistant_width = if assistant_embedded_target {
            assistant_target_width * assistant_progress
        } else if assistant_mounted {
            assistant_target_width
        } else {
            0.
        };
        self.assistant_embedded = assistant_mounted && assistant_embedded_target;
        let fullscreen_assistant_page =
            fullscreen && self.assistant_open && !self.assistant_embedded;
        self.assistant_page_mode = fullscreen_assistant_page;
        self.assistant_columns = if self.assistant_open {
            if self.assistant_embedded { 2 } else { 1 }
        } else {
            0
        };
        if fullscreen {
            return self.render_fullscreen_video(
                window,
                cx,
                assistant_progress,
                assistant_target_width,
                assistant_embedded_target,
                assistant_mounted,
            );
        }
        let navigation_progress = self.navigation_progress();
        let compact_video_header = self.page == "video"
            && window.viewport_size().width - px(224. * navigation_progress) < px(380.);
        if let Some((started, _)) = self.navigation_motion {
            if started.elapsed() < Duration::from_millis(240) {
                window.request_animation_frame();
            } else {
                self.navigation_motion = None;
            }
        }
        // Fully open narrow pages let the assistant own the page body, so the
        // learning content underneath is only built while it is still visible.
        let settled_narrow_page =
            self.assistant_open && assistant_progress >= 1. && !assistant_embedded_target;
        let narrow_assistant = self.assistant_open && !self.assistant_embedded;
        self.assistant_page_mode = narrow_assistant;
        self.assistant_columns = if self.assistant_open {
            if self.assistant_embedded { 2 } else { 1 }
        } else {
            0
        };
        let mount = if assistant_embedded_target {
            assistant_ui::Mount::Column
        } else {
            assistant_ui::Mount::Page
        };
        let mut assistant = if assistant_mounted {
            Some(self.assistant_view(window, cx, mount, assistant_target_width))
        } else {
            None
        };
        let page_body = if settled_narrow_page {
            assistant
                .take()
                .expect("settled narrow page mounts the assistant panel")
        } else {
            let content = self.content(window, cx);
            let scroll = div()
                .id("page-scroll")
                .track_scroll(&self.page_scroll)
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_y_scroll()
                .restrict_scroll_to_axis()
                .when(
                    self.page == "pdf" && self.reading.ebook_reading.is_none(),
                    |view| view.overflow_x_scroll(),
                )
                .p_8()
                .when(self.page == "video" || self.page == "listening", |v| {
                    v.p_4()
                })
                .when(
                    self.page == "pdf"
                        && (self.reading.pdf_path.is_some()
                            || self.reading.ebook_reading.is_some()),
                    |view| view.pb(px(88.)),
                )
                .child(content);
            let content_body = if self.page == "pdf" {
                let selected =
                    self.reading.pdf_path.is_some() || self.reading.ebook_reading.is_some();
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(scroll)
                    .when(selected, |view| view.child(self.reading_nav_dock(cx)))
                    .when(self.reading_panel_open(), |view| {
                        view.child(self.reading_panel_backdrop(cx))
                    })
                    .when_some(self.reading_panel(cx), |view, panel| view.child(panel))
                    .into_any_element()
            } else {
                scroll.into_any_element()
            };
            if assistant_embedded_target {
                content_body
            } else if let Some(panel) = assistant.take() {
                // Narrow pages ride over the content with a short proportional
                // travel and a linear fade; the parent clips the offset.
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(content_body)
                    .child(assistant_scrim(
                        "assistant-slide-page-scrim",
                        assistant_progress,
                    ))
                    .child(assistant_slide_page(
                        "assistant-slide-page",
                        panel,
                        assistant_progress,
                    ))
                    .into_any_element()
            } else {
                content_body
            }
        };
        let nav = self.render_navigation_sidebar(ui, cx);
        let root = div()
            .id("app")
            .relative()
            .track_focus(&self.focus)
            .key_context("Clarora")
            .child(self.subtitle_copy_anchor(cx));
        let root = self.attach_shell_handlers(root, cx);
        root.size_full()
            .flex()
            .bg(design::canvas(cx))
            .text_color(cx.theme().foreground)
            .text_size(px(14.))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.handle_global_key_down(event, window, cx);
            }))
            // The "Clarora" context binds Cmd/Ctrl+C to transcript copy and a
            // focused input can claim it too. While an image preview is open,
            // copy that image instead of letting those handlers win.
            .capture_action(
                cx.listener(|this, _: &CopyTranscriptSelection, window, cx| {
                    if this.focus_note_preview.is_some() {
                        this.copy_focus_note_preview(window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .capture_action(
                cx.listener(|this, _: &gpui_component::input::Copy, window, cx| {
                    if this.focus_note_preview.is_some() {
                        this.copy_focus_note_preview(window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .when(navigation_progress > 0., |view| {
                view.child(
                    div()
                        .id("navigation-slide")
                        .relative()
                        .w(px(224. * navigation_progress))
                        .flex_shrink_0()
                        .h_full()
                        .overflow_hidden()
                        .child(
                            nav.absolute()
                                .top_0()
                                .left(px(224. * (navigation_progress - 1.))),
                        ),
                )
            })
            .child(self.render_main_column(
                ui,
                title,
                subtitle,
                beta,
                compact_video_header,
                page_body,
                window,
                cx,
            ))
            .when_some(assistant, |view, panel| {
                view.child(assistant_slide_column(
                    panel,
                    assistant_target_width,
                    assistant_progress,
                ))
            })
            .when(self.page == "listening" && self.audio.note_open, |view| {
                view.child(self.audio_note_panel(window, cx))
            })
            .when(self.focus_note_open, |view| {
                view.child(self.focus_note_overlay(window, cx))
            })
            .when(self.focus_note_preview.is_some(), |view| {
                view.child(self.focus_note_preview_overlay(cx))
            })
            .children(self.selection_offer(window, cx))
            .children(self.dictionary_lookup_view(window, cx))
            .when(self.page == "listening", |view| {
                view.children(self.annotation_editor_view(window, cx))
                    .children(self.annotation_bubble_view(window, cx))
            })
            .children(self.feedback_view(window, cx))
            .children(self.video_part_confirmation_view(window, cx))
            .when(self.learning_skill_generation.is_open(), |view| {
                view.child(self.learning_skill_generation_overlay(window, cx))
            })
            .into_any_element()
    }
}

impl AppView {
    /// Page targeted by a sidebar click. The merged plan/stats entry is a
    /// no-op while already inside either sub-page and otherwise restores the
    /// last visited sub-tab.
    pub(super) fn sidebar_click_target(&self, key: &str) -> Option<String> {
        if key == "plan" {
            if matches!(self.page.as_str(), "plan" | "stats") {
                None
            } else {
                Some(self.plan_stats_tab.clone())
            }
        } else {
            Some(key.to_string())
        }
    }

    fn render_fullscreen_video(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        assistant_progress: f32,
        assistant_width: f32,
        assistant_embedded: bool,
        assistant_mounted: bool,
    ) -> AnyElement {
        let assistant = if assistant_mounted {
            Some(self.assistant_view(
                window,
                cx,
                if assistant_embedded {
                    assistant_ui::Mount::Column
                } else {
                    assistant_ui::Mount::Page
                },
                assistant_width,
            ))
        } else {
            None
        };
        let selection = self.selection_offer(window, cx);
        let mut root = div().relative().size_full().overflow_hidden();
        if assistant_embedded {
            root = root.flex().child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.fullscreen_video(window, cx)),
            );
            if let Some(panel) = assistant {
                root = root.child(assistant_slide_column(
                    panel,
                    assistant_width,
                    assistant_progress,
                ));
            }
        } else if assistant_mounted {
            root = root.key_context("VideoFullscreen").track_focus(&self.focus);
            if let Some(panel) = assistant {
                if self.assistant_open && assistant_progress >= 1. {
                    // At rest the assistant replaces the video, exactly as the
                    // previous full-page drawer did.
                    root = root.child(panel);
                } else {
                    // Sliding in: keep the video behind the drawer.
                    root = root
                        .child(self.fullscreen_video(window, cx))
                        .child(assistant_scrim(
                            "assistant-slide-fullscreen-scrim",
                            assistant_progress,
                        ))
                        .child(assistant_slide_page(
                            "assistant-slide-fullscreen",
                            panel,
                            assistant_progress,
                        ));
                }
            }
        } else {
            root = root.child(self.fullscreen_video(window, cx));
        }
        let handle_video_escape = assistant_mounted && !assistant_embedded;
        root = root.on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key != "escape" {
                return;
            }
            if this.dictionary.lookup.is_some() {
                this.handle(Action::DictionaryClose, window, cx);
                cx.stop_propagation();
            } else if this.focus_note_preview.is_some() {
                this.handle(Action::FocusNotePreviewClose, window, cx);
                cx.stop_propagation();
            } else if this.focus_note_open && this.focus_note_editing.is_some() {
                this.handle(Action::FocusNoteEditCancel, window, cx);
                cx.stop_propagation();
            } else if handle_video_escape {
                if this.assistant_open {
                    this.handle(Action::Assistant, window, cx);
                } else {
                    this.leave_video_fullscreen(window, cx);
                }
                cx.stop_propagation();
            }
        }));
        root.when(self.focus_note_open, |view| {
            view.child(self.focus_note_overlay(window, cx))
        })
        .when(self.focus_note_preview.is_some(), |view| {
            view.child(self.focus_note_preview_overlay(cx))
        })
        .children(selection)
        .children(self.dictionary_lookup_view(window, cx))
        .children(self.feedback_view(window, cx))
        .children(self.video_part_confirmation_view(window, cx))
        .when(self.learning_skill_generation.is_open(), |view| {
            view.child(self.learning_skill_generation_overlay(window, cx))
        })
        .into_any_element()
    }

    fn render_navigation_sidebar(&mut self, ui: UiLang, cx: &mut Context<Self>) -> Div {
        let mut links = div()
            .id("navigation-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        // Keep existing Cmd/Ctrl+number assignments while showing review spaces last.
        for key in NAV_ORDER.iter().copied() {
            if let Some(section) = Some(ui.section(key)).filter(|section| !section.is_empty()) {
                links = links.child(
                    div()
                        .px_3()
                        .pt_5()
                        .pb_2()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(section),
                );
            }
            let selected = if key == "plan" {
                matches!(self.page.as_str(), "plan" | "stats")
            } else {
                self.page == key
            };
            let beta = matches!(key, "ocr" | "saved");
            let label = if key == "plan" {
                ui.text("计划与统计", "Plan y estadísticas")
            } else {
                ui.page(key).0
            };
            let key = key.to_string();
            links = links.child(
                div()
                    .id(SharedString::from(format!("nav-{key}")))
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2p5()
                    .rounded_lg()
                    .cursor_pointer()
                    .text_sm()
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .bg(if selected {
                        cx.theme().accent
                    } else {
                        transparent_black()
                    })
                    .text_color(if selected {
                        cx.theme().accent_foreground
                    } else {
                        cx.theme().foreground
                    })
                    .hover(|s| s.bg(cx.theme().accent))
                    .child(design::icon(
                        &key,
                        if selected {
                            cx.theme().primary
                        } else {
                            cx.theme().muted_foreground
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(label)
                            .when(beta, |v| {
                                v.child(
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(cx.theme().primary.opacity(0.14))
                                        .text_color(cx.theme().primary)
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("Beta"),
                                )
                            }),
                    )
                    .when(selected, |v| {
                        v.child(div().size(px(5.)).rounded_full().bg(cx.theme().primary))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(target) = this.sidebar_click_target(&key) {
                            this.handle(Action::Page(target), window, cx);
                        }
                    })),
            );
        }
        div()
            .w(px(224.))
            .flex_shrink_0()
            .h_full()
            .px_4()
            .py_6()
            .flex()
            .flex_col()
            .bg(design::rail(cx))
            .child(
                div()
                    .px_2()
                    .pb_4()
                    .flex()
                    .gap_3()
                    .items_center()
                    .child(img("branding/clarora-mark.png").size(px(36.)))
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .child("Clarora"),
                    ),
            )
            .child(links)
            .child(
                div()
                    .pt_4()
                    .px_2()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.ui_lang.text("本机学习空间", "Espacio local")),
                    )
                    .child(
                        self.button(
                            "nav-theme",
                            ui.text("明 / 暗", "Claro / oscuro"),
                            Action::Theme,
                            cx,
                        )
                        .ghost(),
                    ),
            )
    }

    fn attach_shell_handlers(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, _| {
            if event.button == MouseButton::Left {
                this.assistant.press = Some(event.position);
                this.assistant.last_press = Some(event.position);
                this.assistant.last_source = assistant_ui::SelectionSource::Other;
                this.assistant.dragging = false;
            }
        }))
        .capture_any_mouse_up(cx.listener(|this, event: &MouseUpEvent, window, cx| {
            this.audio.text_edge_drag = None;
            if event.button == MouseButton::Left && this.assistant.dragging {
                this.offer_assistant_selection(event.position, window, cx);
            } else if event.button == MouseButton::Left {
                this.assistant.offer = None;
                cx.notify();
            }
            this.assistant.press = None;
            this.assistant.dragging = false;
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, _| {
                this.subtitle_text.borrow_mut().block_click = false;
                // Any background click dismisses transient overlays; the
                // annotation editor keeps focus until saved or cancelled.
                if this.dictionary.lookup.is_some() {
                    this.dictionary.close_lookup();
                }
                if this.audio.annotation_bubble.is_some() {
                    this.audio.annotation_bubble = None;
                }
            }),
        )
        .on_action(cx.listener(|this, _: &ToggleFloatingWindow, window, cx| {
            this.toggle_floating_window(window, cx);
        }))
        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
            if let Some(start) = this.audio.text_edge_drag {
                if event.dragging() {
                    let time = this
                        .subtitle_text
                        .borrow()
                        .audio_time_at(event.position, &this.audio.cues);
                    if let Some(time) = time {
                        this.handle(Action::Boundary(time, start), window, cx);
                    }
                }
                return;
            }
            this.subtitle_drag_update(event, cx);
            if event.dragging()
                && this
                    .assistant
                    .press
                    .is_some_and(|p| (event.position - p).magnitude() >= 4.)
            {
                this.assistant.dragging = true;
            }
            if let Some((start, width)) = this.video.resize {
                if event.dragging() {
                    let available = (f32::from(window.viewport_size().width)
                        - if this.navigation_open { 224. } else { 0. }
                        - if this.assistant_embedded {
                            this.assistant_width
                        } else {
                            0.
                        }
                        - 32.)
                        .max(300.);
                    this.video.panel_width = (width - f32::from(event.position.x - start))
                        .clamp(300., (available * 0.48).max(300.));
                    cx.notify();
                } else {
                    this.video.resize = None;
                }
            }
        }))
        .on_action(cx.listener(|this, _: &OpenFile, window, cx| {
            if window.has_active_dialog(cx) || matches!(this.page.as_str(), "writing" | "sentences")
            {
                return;
            }
            let kind = match this.page.as_str() {
                "pdf" => "pdf",
                "video" => "video",
                "ocr" => "ocr",
                "speaking" => "recording",
                "library" | "listening" => "audio",
                _ => "words",
            };
            this.pick(kind, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Quit, _, cx| {
            cx.stop_propagation();
            this.prepare_close(cx);
        }))
        .on_action(cx.listener(|this, _: &NextVideoPart, window, cx| {
            if this.page == "video"
                && let Some(index) = this
                    .video
                    .series
                    .as_ref()
                    .and_then(|s| s.current)
                    .map(|i| i + 1)
            {
                this.handle(Action::SelectPart(index), window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &PreviousVideoPart, window, cx| {
            if this.page == "video"
                && let Some(index) = this
                    .video
                    .series
                    .as_ref()
                    .and_then(|s| s.current)
                    .and_then(|i| i.checked_sub(1))
            {
                this.handle(Action::SelectPart(index), window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ReadVideoParts, window, cx| {
            if this.page == "video" {
                this.handle(Action::ReadParts, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ToggleVideoFullscreen, window, cx| {
            this.handle(Action::VideoFullscreen, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ToggleVideoPrecision, window, cx| {
            if this.page == "video" {
                this.handle(Action::VideoPrecision, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &MarkVideoA, window, cx| {
            if this.page == "video" {
                this.handle(Action::Mark(true), window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &MarkVideoB, window, cx| {
            if this.page == "video" {
                this.handle(Action::Mark(false), window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ClearVideoLoop, window, cx| {
            if this.page == "video" {
                this.handle(Action::VideoClearLoop, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &RepeatVideoCue, window, cx| {
            if this.page == "video" {
                this.handle(Action::VideoRepeatCue, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &PreviousVideoSentence, window, cx| {
            if this.page == "video" {
                this.handle(Action::VideoSentence(false), window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &NextVideoSentence, window, cx| {
            if this.page == "video" {
                this.handle(Action::VideoSentence(true), window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &AskVideoCurrent, window, cx| {
            this.handle(Action::VideoAsk(video_qa::Scope::Current), window, cx);
        }))
        .on_action(cx.listener(|this, _: &AskVideoAll, window, cx| {
            this.handle(Action::VideoAskTranscript, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Shortcuts, window, cx| {
            this.handle(Action::Shortcuts, window, cx);
        }))
        .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
            this.handle(Action::Page("settings".into()), window, cx);
        }))
        .on_action(cx.listener(|this, _: &DownloadLocalModel, window, cx| {
            if this.page == "settings" {
                // Surface the download progress even when the shortcut was
                // pressed from another settings section.
                this.settings.active_tab = crate::app_state::SettingsTab::Transcription;
                this.handle(
                    Action::Models(this.value(crate::InputKey::LocalModel, cx)),
                    window,
                    cx,
                );
            }
        }))
        .on_action(cx.listener(|this, _: &CancelTask, window, cx| {
            let action = if this.tasks.foreground.is_running() {
                Action::Cancel
            } else if this.tasks.audio_subtitles.lane.is_running() {
                Action::CancelAudioSubtitles
            } else if this.tasks.audio_sense_groups.lane.is_running() {
                let token = this
                    .tasks
                    .audio_sense_groups
                    .target
                    .as_ref()
                    .map(|target| target.job_token.clone())
                    .unwrap_or_default();
                Action::AudioSenseGroupsCancel(token)
            } else {
                Action::CancelModel
            };
            this.handle(action, window, cx);
        }))
        .on_action(cx.listener(|this, _: &TranscribeVideo, window, cx| {
            this.handle(Action::VideoTranscribe, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ComposeSentence, window, cx| {
            if this.page != "flashcard" {
                this.handle(Action::Page("flashcard".into()), window, cx);
            }
            if this.editing.is_some() || this.composer_open {
                // Reuse the open composer and its draft; never clear typed text.
                this.page_scroll.set_offset(Point::default());
                this.inputs
                    .textarea(crate::InputKey::Front)
                    .update(cx, |state, cx| state.focus(window, cx));
                cx.notify();
                return;
            }
            this.composer_open = true;
            this.set(crate::InputKey::Front, String::new(), window, cx);
            this.set(crate::InputKey::Back, String::new(), window, cx);
            this.page_scroll.set_offset(Point::default());
            this.inputs
                .textarea(crate::InputKey::Front)
                .update(cx, |state, cx| state.focus(window, cx));
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &ToggleAppearance, window, cx| {
            this.handle(Action::Theme, window, cx)
        }))
        .on_action(cx.listener(|this, _: &ToggleNavigation, window, cx| {
            this.handle(Action::Navigation, window, cx)
        }))
        .on_action(cx.listener(|this, _: &ToggleAssistant, window, cx| {
            this.handle(Action::Assistant, window, cx)
        }))
        .on_action(cx.listener(|this, _: &QuoteSelectedText, window, cx| {
            this.offer_assistant_selection(point(px(360.), px(180.)), window, cx);
        }))
        .on_action(cx.listener(|this, _: &CopyTranscriptSelection, _, cx| {
            if let Some(text) = this.transcript_selection_text() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                cx.stop_propagation();
            }
        }))
        .on_action(cx.listener(|this, _: &PdfZoomIn, window, cx| {
            if this.page == "pdf" {
                this.handle(Action::PdfZoom(200), window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &PdfZoomOut, window, cx| {
            if this.page == "pdf" {
                this.handle(Action::PdfZoom(-200), window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &AskAi, window, cx| {
            if !this.assistant.enabled {
                this.open_assistant(window, cx);
            }
            this.handle(Action::Chat, window, cx)
        }))
        .on_action(cx.listener(|this, _: &ToggleBlindListening, window, cx| {
            this.handle(Action::AudioBlind(!this.audio.blind.enabled), window, cx);
        }))
        .on_action(cx.listener(|this, _: &RevealBlindSentence, window, cx| {
            this.handle(Action::AudioBlindReveal, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ResumeBlindListening, window, cx| {
            this.handle(Action::AudioBlindResume(false), window, cx);
        }))
        .on_action(cx.listener(|this, _: &RestartBlindListening, window, cx| {
            this.handle(Action::AudioBlindResume(true), window, cx);
        }))
        .on_action(cx.listener(|this, _: &ViewAudioTranscript, window, cx| {
            this.handle(Action::AudioBlind(false), window, cx);
        }))
        .on_action(cx.listener(|this, _: &NewChat, window, cx| {
            this.open_assistant(window, cx);
            this.handle(Action::ChatSession(String::new()), window, cx);
        }))
        .on_action(cx.listener(|this, _: &Forward, window, cx| {
            if this.page == "writing" {
                return;
            }
            if this.page == "listening" {
                this.switch_audio_shortcut(1, window, cx);
                return;
            }
            this.handle(
                if this.page == "pdf" {
                    Action::PdfPage(1)
                } else {
                    Action::Next
                },
                window,
                cx,
            )
        }))
        .on_action(cx.listener(|this, _: &ReadingPageUp, window, cx| {
            if window.focused(cx) == Some(this.focus.clone())
                && this.page == "pdf"
                && (this.reading.pdf_path.is_some() || this.reading.ebook_reading.is_some())
            {
                this.handle(Action::PdfPage(-1), window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ReadingPageDown, window, cx| {
            if window.focused(cx) == Some(this.focus.clone())
                && this.page == "pdf"
                && (this.reading.pdf_path.is_some() || this.reading.ebook_reading.is_some())
            {
                this.handle(Action::PdfPage(1), window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &Backward, window, cx| {
            if this.page == "writing" {
                return;
            }
            if this.page == "listening" {
                this.switch_audio_shortcut(-1, window, cx);
                return;
            }
            this.handle(
                if this.page == "pdf" {
                    Action::PdfPage(-1)
                } else {
                    Action::Previous
                },
                window,
                cx,
            )
        }))
    }

    fn handle_global_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "tab"
            && !window
                .context_stack()
                .iter()
                .any(|context| context.contains("Input") || context.contains("PopupMenu"))
        {
            if event.keystroke.modifiers.shift {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.learning_skill_generation.is_open() && event.keystroke.key == "escape" {
            self.handle(
                Action::Skill(crate::domains::skills::Command::CloseGeneration),
                window,
                cx,
            );
            cx.stop_propagation();
            return;
        }
        if self.focus_note_preview.is_some() && event.keystroke.key == "escape" {
            self.handle(Action::FocusNotePreviewClose, window, cx);
            cx.stop_propagation();
            return;
        }
        if self.focus_note_open
            && self.focus_note_editing.is_some()
            && event.keystroke.key == "escape"
            && !window.has_active_dialog(cx)
        {
            self.handle(Action::FocusNoteEditCancel, window, cx);
            cx.stop_propagation();
            return;
        }
        if self.focus_note_preview.is_some()
            && event.keystroke.key == "c"
            && !event.keystroke.modifiers.alt
            && !event.keystroke.modifiers.shift
            && (event.keystroke.modifiers.control
                || (cfg!(target_os = "macos") && event.keystroke.modifiers.platform))
        {
            self.copy_focus_note_preview(window, cx);
            cx.stop_propagation();
            return;
        }
        let navigate_back = if cfg!(target_os = "macos") {
            event.keystroke.modifiers.platform && event.keystroke.key == "["
        } else {
            event.keystroke.modifiers.alt && event.keystroke.key == "left"
        };
        if navigate_back
            && !self.nav_history.is_empty()
            && !window.has_active_dialog(cx)
            && !window
                .context_stack()
                .iter()
                .any(|context| context.contains("Input") || context.contains("PopupMenu"))
        {
            self.handle(Action::NavigateBack, window, cx);
            cx.stop_propagation();
            return;
        }
        let navigate_forward = if cfg!(target_os = "macos") {
            event.keystroke.modifiers.platform && event.keystroke.key == "]"
        } else {
            event.keystroke.modifiers.alt && event.keystroke.key == "right"
        };
        if navigate_forward
            && !self.nav_forward.is_empty()
            && !window.has_active_dialog(cx)
            && !window
                .context_stack()
                .iter()
                .any(|context| context.contains("Input") || context.contains("PopupMenu"))
        {
            self.handle(Action::NavigateForward, window, cx);
            cx.stop_propagation();
            return;
        }
        if self.page == "listening"
            && event.keystroke.key == "escape"
            && (self.audio.annotation_editor.is_some() || self.audio.annotation_bubble.is_some())
        {
            self.handle(Action::AudioAnnotationCancel, window, cx);
            cx.stop_propagation();
            return;
        }
        let undo_modifier = event.keystroke.modifiers.control || event.keystroke.modifiers.platform;
        if self.page == "flashcard"
            && event.keystroke.key == "z"
            && undo_modifier
            && !event.keystroke.modifiers.alt
            && !event.keystroke.modifiers.shift
            && !event.is_held
            && self
                .grade_undo
                .as_ref()
                .is_some_and(|undo| undo.at.elapsed() <= std::time::Duration::from_secs(10))
            && !window.has_active_dialog(cx)
            && !window
                .context_stack()
                .iter()
                .any(|context| context.contains("Input") || context.contains("PopupMenu"))
        {
            self.handle(Action::UndoGrade, window, cx);
            cx.stop_propagation();
            return;
        }
        if self.handle_card_study_key(event, window, cx) {
            cx.stop_propagation();
            return;
        }
        if self.handle_sentence_search_key(event, window, cx) {
            cx.stop_propagation();
            return;
        }
        if self.handle_audio_arrow_key(event, window, cx) {
            cx.stop_propagation();
            return;
        }
        if self.handle_video_arrow_key(event, window, cx) {
            cx.stop_propagation();
            return;
        }
        if self.page == "ocr"
            && event.keystroke.key == "v"
            && !event.keystroke.modifiers.alt
            && !event.keystroke.modifiers.shift
            && (event.keystroke.modifiers.control
                || (cfg!(target_os = "macos") && event.keystroke.modifiers.platform))
            && !window.has_active_dialog(cx)
            && !window
                .context_stack()
                .iter()
                .any(|context| context.contains("Input") || context.contains("PopupMenu"))
        {
            self.handle(Action::PasteOcrImage, window, cx);
            cx.stop_propagation();
            return;
        }
        if event.keystroke.modifiers.control
            || (cfg!(target_os = "macos") && event.keystroke.modifiers.platform)
        {
            if let Ok(index) = event.keystroke.key.parse::<usize>()
                && index >= 1
                && index <= PAGES.len()
            {
                self.handle(Action::Page(PAGES[index - 1].0.into()), window, cx);
                return;
            }
            return;
        }
        if matches!(self.page.as_str(), "writing" | "sentences") {
            return;
        }
        let subtitle_focus = self.subtitle_text.borrow().focus.clone();
        if window.focused(cx) == Some(self.focus.clone())
            || window.focused(cx) == Some(subtitle_focus)
        {
            if self.page == "listening"
                && self.audio.blind.enabled
                && !event.keystroke.modifiers.alt
                && !event.keystroke.modifiers.shift
            {
                let action = match event.keystroke.key.as_str() {
                    "r" => Some(Action::AudioBlindSentence(0)),
                    "up" => Some(Action::AudioBlindSentence(-1)),
                    "down" => Some(Action::AudioBlindSentence(1)),
                    "h" => Some(if self.audio.blind.revealed.is_some() {
                        Action::AudioBlindHide
                    } else {
                        Action::AudioBlindReveal
                    }),
                    "c" => Some(Action::AudioBlindResume(false)),
                    _ => None,
                };
                if let Some(action) = action {
                    self.handle(action, window, cx);
                    cx.stop_propagation();
                    return;
                }
            }
            let grade_shortcut_allowed = self.page == "flashcard"
                && self.due
                && self.revealed
                && !event.is_held
                && !event.keystroke.modifiers.control
                && !event.keystroke.modifiers.alt
                && !event.keystroke.modifiers.shift
                && !event.keystroke.modifiers.platform
                && !event.keystroke.modifiers.function
                && !window.has_active_dialog(cx)
                && !window
                    .context_stack()
                    .iter()
                    .any(|context| context.contains("Input") || context.contains("PopupMenu"));
            match event.keystroke.key.as_str() {
                "space" if !matches!(self.page.as_str(), "flashcard" | "discover") => {
                    self.handle(Action::Play, window, cx)
                }
                "right" if self.page != "listening" => self.handle(
                    if ["video", "listening"].contains(&self.page.as_str()) {
                        self.video_horizontal_action(true)
                    } else {
                        Action::Next
                    },
                    window,
                    cx,
                ),
                "left" if self.page != "listening" => self.handle(
                    if ["video", "listening"].contains(&self.page.as_str()) {
                        self.video_horizontal_action(false)
                    } else {
                        Action::Previous
                    },
                    window,
                    cx,
                ),
                "1" if grade_shortcut_allowed => {
                    self.handle(Action::Grade("again".into()), window, cx)
                }
                "2" if grade_shortcut_allowed => {
                    self.handle(Action::Grade("hard".into()), window, cx)
                }
                "3" if grade_shortcut_allowed => {
                    self.handle(Action::Grade("good".into()), window, cx)
                }
                _ => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_main_column(
        &mut self,
        ui: UiLang,
        title: &'static str,
        subtitle: &'static str,
        beta: bool,
        compact_video_header: bool,
        page_body: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px_8()
                            .when(compact_video_header, |header| header.px_3())
                            .py_6()
                            .when(self.page == "video" || self.page == "listening", |v| {
                                v.py_3()
                            })
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .bg(design::canvas(cx))
                            .flex()
                            .justify_between()
                            .items_center()
                            .flex_wrap()
                            .gap_4()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .when(compact_video_header, |heading| heading.w_full())
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_3()
                                            .flex_wrap()
                                            .child(
                                                self.button(
                                                    "navigation-toggle",
                                                    if self.navigation_open {
                                                        ui.text("收起导航", "Ocultar navegación")
                                                    } else {
                                                        ui.text("展开导航", "Mostrar navegación")
                                                    },
                                                    Action::Navigation,
                                                    cx,
                                                )
                                                .icon(
                                                    Icon::new(IconName::ChevronDown)
                                                        .path(if self.navigation_open {
                                                            "ui/sidebar-close.svg"
                                                        } else {
                                                            "ui/sidebar-open.svg"
                                                        })
                                                        .size(px(22.)),
                                                )
                                                .h(px(36.))
                                                .px_3()
                                                .flex_shrink_0()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .cursor_pointer()
                                                .border_1()
                                                .border_color(cx.theme().primary.opacity(0.45))
                                                .custom(
                                                    ButtonCustomVariant::new(cx)
                                                        .color(cx.theme().accent)
                                                        .foreground(cx.theme().primary)
                                                        .hover(cx.theme().primary.opacity(0.16))
                                                        .active(cx.theme().primary.opacity(0.24)),
                                                )
                                                .tooltip(if cfg!(target_os = "macos") {
                                                    ui.text("显示或隐藏左侧导航 · ⌘B", "Mostrar u ocultar navegación · ⌘B")
                                                } else {
                                                    ui.text("显示或隐藏左侧导航 · Ctrl+B", "Mostrar u ocultar navegación · Ctrl+B")
                                                }),
                                            )
                                            .when(
                                                !self.nav_history.is_empty()
                                                    || !self.nav_forward.is_empty(),
                                                |row| {
                                                    let back_target = self
                                                        .nav_history
                                                        .last()
                                                        .map(|entry| entry.page.as_str());
                                                    let back_shortcut = if cfg!(target_os = "macos")
                                                    {
                                                        "⌘["
                                                    } else {
                                                        "Alt+←"
                                                    };
                                                    let back_tip = match (ui, back_target) {
                                                        (UiLang::Zh, Some(target)) => format!(
                                                            "返回 {} ({back_shortcut})",
                                                            ui.page(target).0
                                                        ),
                                                        (UiLang::Es, Some(target)) => format!(
                                                            "Volver a {} ({back_shortcut})",
                                                            ui.page(target).0
                                                        ),
                                                        (UiLang::Zh, None) => {
                                                            format!("没有可返回的页面 ({back_shortcut})")
                                                        }
                                                        (UiLang::Es, None) => format!(
                                                            "No hay páginas para volver ({back_shortcut})"
                                                        ),
                                                    };
                                                    let forward_target = self
                                                        .nav_forward
                                                        .last()
                                                        .map(|entry| entry.page.as_str());
                                                    let forward_shortcut =
                                                        if cfg!(target_os = "macos") {
                                                            "⌘]"
                                                        } else {
                                                            "Alt+→"
                                                        };
                                                    let forward_tip = match (ui, forward_target) {
                                                        (UiLang::Zh, Some(target)) => format!(
                                                            "前进 {} ({forward_shortcut})",
                                                            ui.page(target).0
                                                        ),
                                                        (UiLang::Es, Some(target)) => format!(
                                                            "Avanzar a {} ({forward_shortcut})",
                                                            ui.page(target).0
                                                        ),
                                                        (UiLang::Zh, None) => format!(
                                                            "没有可前进的页面 ({forward_shortcut})"
                                                        ),
                                                        (UiLang::Es, None) => format!(
                                                            "No hay páginas para avanzar ({forward_shortcut})"
                                                        ),
                                                    };
                                                    row.child(
                                                        div()
                                                            .flex()
                                                            .flex_shrink_0()
                                                            .gap_1()
                                                            .child(
                                                                self.button(
                                                                    "nav-back",
                                                                    "←",
                                                                    Action::NavigateBack,
                                                                    cx,
                                                                )
                                                                .outline()
                                                                .small()
                                                                .h(px(36.))
                                                                .px_3()
                                                                .cursor_pointer()
                                                                .disabled(
                                                                    self.nav_history.is_empty(),
                                                                )
                                                                .tooltip(back_tip),
                                                            )
                                                            .child(
                                                                self.button(
                                                                    "nav-forward",
                                                                    "→",
                                                                    Action::NavigateForward,
                                                                    cx,
                                                                )
                                                                .outline()
                                                                .small()
                                                                .h(px(36.))
                                                                .px_3()
                                                                .cursor_pointer()
                                                                .disabled(
                                                                    self.nav_forward.is_empty(),
                                                                )
                                                                .tooltip(forward_tip),
                                                            ),
                                                    )
                                                },
                                            )
                                            .when(!compact_video_header, |row| {
                                                row.child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child(format!(
                                                            "CLARORA  /  {}",
                                                            self.ui_lang.text(
                                                                "学习空间",
                                                                "Espacio de estudio"
                                                            )
                                                        )),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .when(self.page == "video", |row| row.flex_wrap())
                                            .child(
                                                div()
                                                    .text_size(px(27.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(title),
                                            )
                                            .when(self.page == "video", |row| {
                                                row.child(
                                                    self.button(
                                                        "video-import",
                                                        ui.text("＋ 导入视频", "＋ Importar vídeo"),
                                                        Action::VideoImport,
                                                        cx,
                                                    )
                                                    .primary()
                                                    .h(px(32.))
                                                    .cursor_pointer()
                                                    .disabled(self.tasks.foreground.is_running()),
                                                )
                                            })
                                            .when(self.page == "flashcard", |row| {
                                                row.child(
                                                    self.button(
                                                        "add-sentence",
                                                        if self.editing.is_some() {
                                                            ui.text("取消编辑", "Cancelar edición")
                                                        } else if self.composer_open {
                                                            ui.text("收起添加", "Cerrar el formulario")
                                                        } else {
                                                            ui.text("＋ 添加句子", "＋ Añadir frase")
                                                        },
                                                        Action::Composer,
                                                        cx,
                                                    )
                                                    .outline()
                                                    .h(px(32.))
                                                    .px_3()
                                                    .selected(self.composer_open)
                                                    .tooltip(if cfg!(target_os = "macos") {
                                                        ui.text("手动输入句子加入闪卡 · ⌘⇧N", "Añadir una frase a las tarjetas · ⌘⇧N")
                                                    } else {
                                                        ui.text("手动输入句子加入闪卡 · Ctrl+Shift+N", "Añadir una frase a las tarjetas · Ctrl+Shift+N")
                                                    }),
                                                )
                                            })
                                            .when(self.page == "flashcard", |row| row.flex_wrap())
                                            .when(self.page == "listening", |row| {
                                                row.child(self.audio_group_header_menu(cx))
                                                    .child(self.audio_current_header_menu(cx))
                                            })
                                            .when(self.page == "video", |row| {
                                                let starred = self
                                                    .video
                                                    .collection
                                                    .items
                                                    .iter()
                                                    .filter(|video| {
                                                        video_library::matches_group(
                                                            video,
                                                            &self.video.group,
                                                        ) && clarora_gpui::video_stars::video_starred_in(
                                                            &self.video.starred_keys,
                                                            video,
                                                        )
                                                    })
                                                    .count();
                                                let filter_label: SharedString = match ui {
                                                    UiLang::Zh => {
                                                        match (self.video.star_only, starred) {
                                                            (true, 0) => "只看星标 ✓".into(),
                                                            (true, n) => {
                                                                format!("只看星标 · {n} ✓").into()
                                                            }
                                                            (false, 0) => "只看星标".into(),
                                                            (false, n) => {
                                                                format!("只看星标 ({n})").into()
                                                            }
                                                        }
                                                    }
                                                    UiLang::Es => {
                                                        match (self.video.star_only, starred) {
                                                            (true, 0) => {
                                                                "Solo destacadas ✓".into()
                                                            }
                                                            (true, n) => format!(
                                                                "Solo destacadas · {n} ✓"
                                                            )
                                                            .into(),
                                                            (false, 0) => {
                                                                "Solo destacadas".into()
                                                            }
                                                            (false, n) => {
                                                                format!("Solo destacadas ({n})")
                                                                    .into()
                                                            }
                                                        }
                                                    }
                                                };
                                                row.child(self.video_group_header_menu(cx))
                                                    .child(self.video_current_star_button(cx))
                                                    .when(
                                                        self.video_current_star_key().is_some(),
                                                        |row| {
                                                            row.child(
                                                                div()
                                                                    .w(px(1.))
                                                                    .h(px(16.))
                                                                    .bg(cx.theme().border),
                                                            )
                                                        },
                                                    )
                                                    .child(
                                                        self.button(
                                                            "video-star-filter",
                                                            filter_label,
                                                            Action::VideoStarFilter,
                                                            cx,
                                                        )
                                                        .when(self.video.star_only, |b| b.primary())
                                                        .when(!self.video.star_only, |b| b.outline())
                                                        .tooltip(if self.video.star_only {
                                                            ui.text(
                                                                "退出筛选，显示全部视频",
                                                                "Salir del filtro y ver todos los vídeos",
                                                            )
                                                        } else {
                                                            ui.text(
                                                                "只显示已标星的视频与 B 站分 P",
                                                                "Ver solo los vídeos y partes destacadas",
                                                            )
                                                        }),
                                                    )
                                            })
                                            .when(
                                                self.page == "pdf"
                                                    && (self.reading.ebook_reading.is_some()
                                                        || self.reading.pdf_path.is_some()),
                                                |row| row.child(self.reading_header_actions(cx)),
                                            )
                                            .when(self.page == "speaking", |row| {
                                                row.child(self.speaking_header_controls(cx))
                                            })
                                            .when(beta, |v| {
                                                v.child(
                                                    div()
                                                        .px_2()
                                                        .py_0p5()
                                                        .rounded_full()
                                                        .bg(cx.theme().primary.opacity(0.14))
                                                        .text_color(cx.theme().primary)
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .child("Beta"),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(subtitle),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_4()
                                    .items_center()
                                    .flex_wrap()
                                    .child(self.computer_focus_control(cx))
                                    .child(
                                        self.button(
                                            "floating-window-toggle",
                                            ui.text("悬浮窗", "Ventana flotante"),
                                            Action::FloatingWindow,
                                            cx,
                                        )
                                        .outline(),
                                    )
                                    .child(
                                        self.button(
                                            "assistant-toggle",
                                            ui.text("✦  学习助手", "✦  Asistente de estudio"),
                                            Action::Assistant,
                                            cx,
                                        )
                                        .outline(),
                                    ),
                            ),
                    )
                    .child(self.focus_timer_bar(window, cx))
                    .children(self.subtitle_task_banner(cx))
                    .child(page_body)
    }
}

/// Soft darkening under a page/fullscreen drawer while it travels over the
/// learning content. At rest the scrim is not part of the tree at all (the
/// fully open layout renders the panel instead of this overlay branch).
fn assistant_scrim(id: &'static str, progress: f32) -> impl IntoElement {
    div()
        .id(id)
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        .when(progress < 1., |view| {
            view.bg(hsla(0., 0., 0., 0.16 * progress.clamp(0., 1.)))
        })
        .when(progress >= 1., |view| view.invisible())
}

/// Narrow and fullscreen drawers share this wrapper: a short proportional
/// travel plus a linear fade. The caller's parent clips the offset.
fn assistant_slide_page(id: &'static str, panel: AnyElement, progress: f32) -> impl IntoElement {
    let offset = (1. - progress.clamp(0., 1.)) * 24.;
    div()
        .id(id)
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(offset))
        .right(px(-offset))
        .opacity(progress.clamp(0., 1.))
        .child(panel)
}

/// Clip a fixed-width assistant column while its slot grows from `0` to
/// `width`. The inner panel keeps its full `width` for every frame, so its
/// contents never reflow mid-flight and only the reserved slot changes.
fn assistant_slide_column(panel: AnyElement, width: f32, progress: f32) -> Div {
    div()
        .relative()
        .h_full()
        .w(px((width * progress.clamp(0., 1.)).max(0.)))
        .flex_shrink_0()
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .h_full()
                .w(px(width))
                .child(panel),
        )
}
