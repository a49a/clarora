//! Root AppView render tree, separated from startup and helpers.
use super::*;

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(debug_assertions)]
        self.capture_chatgpt_settings_layouts(window, cx);
        let mut images = Vec::new();
        if self.video_frame_path().is_some() {
            images.extend(self.media.snapshot.frame.clone());
        }
        if self.page == "pdf" {
            if let Some(reading) = &self.ebook_reading {
                images.extend(reading.images.values().cloned());
            } else {
                images.extend(self.pdf_image.clone());
            }
        }
        self.rendered_images.retain(images, window, cx);
        self.subtitle_text.borrow_mut().begin_frame();
        let ui = self.ui_lang;
        let (title, subtitle) = if self.page == "assistant" {
            ("Clarora", "")
        } else {
            ui.page(&self.page)
        };
        let beta = matches!(self.page.as_str(), "ocr" | "saved");
        if self.video.fullscreen {
            if window.is_fullscreen() {
                if !self.video.fullscreen_seen && !window.has_active_dialog(cx) {
                    window.focus(&self.focus);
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
        self.assistant_width = if self.assistant_open {
            clarora_gpui::assistant::column_width(
                available,
                minimum_content,
                self.assistant.width_mode,
            )
        } else {
            0.
        };
        self.assistant_embedded = self.assistant_open
            && clarora_gpui::assistant::side_by_side(
                available,
                minimum_content,
                self.assistant_width,
                self.assistant.width_mode,
            );
        let fullscreen_assistant_page =
            fullscreen && self.assistant_open && !self.assistant_embedded;
        self.assistant_page_mode = fullscreen_assistant_page;
        self.assistant_columns = if self.assistant_open {
            if self.assistant_embedded { 2 } else { 1 }
        } else {
            0
        };
        if fullscreen {
            let assistant = if self.assistant_open {
                Some(self.assistant_view(
                    window,
                    cx,
                    if self.assistant_embedded {
                        assistant_ui::Mount::Column
                    } else {
                        assistant_ui::Mount::Page
                    },
                ))
            } else {
                None
            };
            let selection = self.selection_offer(window, cx);
            let mut root = div().relative().size_full();
            if self.assistant_embedded {
                root = root.flex().child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(self.fullscreen_video(window, cx)),
                );
                if let Some(assistant) = assistant {
                    root = root.child(assistant);
                }
            } else if self.assistant_open {
                root = root
                    .key_context("VideoFullscreen")
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" {
                            if this.assistant_open {
                                this.handle(Action::Assistant, window, cx);
                            } else {
                                this.leave_video_fullscreen(window, cx);
                            }
                            cx.stop_propagation();
                        }
                    }));
                if let Some(assistant) = assistant {
                    root = root.child(assistant);
                }
            } else {
                root = root.child(self.fullscreen_video(window, cx));
            }
            return root
                .when(self.focus_note_open, |view| {
                    view.child(self.focus_note_overlay(window, cx))
                })
                .children(selection)
                .children(self.feedback_view(window, cx))
                .children(self.video_part_confirmation_view(window, cx))
                .children(Root::render_dialog_layer(window, cx))
                .into_any_element();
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
        let content = self.content(window, cx);
        let narrow_assistant = self.assistant_open && !self.assistant_embedded;
        self.assistant_page_mode = narrow_assistant;
        self.assistant_columns = if self.assistant_open {
            if self.assistant_embedded { 2 } else { 1 }
        } else {
            0
        };
        let mount = if self.assistant_embedded {
            assistant_ui::Mount::Column
        } else {
            assistant_ui::Mount::Page
        };
        let mut assistant = if self.assistant_open {
            Some(self.assistant_view(window, cx, mount))
        } else {
            None
        };
        let page_body = if narrow_assistant {
            assistant.take().expect("narrow assistant")
        } else {
            let scroll = div()
                .id("page-scroll")
                .track_scroll(&self.page_scroll)
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_y_scroll()
                .when(self.page == "pdf", |view| view.overflow_x_scroll())
                .p_8()
                .when(self.page == "video" || self.page == "listening", |v| {
                    v.p_4()
                })
                .when(
                    self.page == "pdf" && (self.pdf_path.is_some() || self.ebook_reading.is_some()),
                    |view| view.pb(px(88.)),
                )
                .child(content);
            if self.page == "pdf" && (self.pdf_path.is_some() || self.ebook_reading.is_some()) {
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(scroll)
                    .child(self.reading_nav_dock(cx))
                    .into_any_element()
            } else {
                scroll.into_any_element()
            }
        };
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
            let selected = self.page == key;
            let beta = matches!(key, "ocr" | "saved");
            let label = ui.page(key).0;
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
                        this.handle(Action::Page(key.clone()), window, cx)
                    })),
            );
        }
        let nav =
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
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_xl()
                                        .font_weight(FontWeight::BOLD)
                                        .child("Clarora"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(ui.text(
                                            "把世界，听得更清楚",
                                            "Escucha el mundo con más claridad",
                                        )),
                                ),
                        ),
                )
                .child(links)
                .child(
                    div()
                        .mt_4()
                        .p_4()
                        .rounded_xl()
                        .bg(cx.theme().background)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            div()
                                .mb_2()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(design::icon("meditation", cx.theme().primary))
                                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(
                                    ui.text("留一点时间给自己", "Reserva un momento para ti"),
                                )),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(ui.text(
                                    "每天一点，积累新的表达。",
                                    "Aprende expresiones nuevas cada día.",
                                )),
                        ),
                )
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
                );
        div()
            .id("app")
            .relative()
            .track_focus(&self.focus)
            .key_context("Clarora")
            .child(self.subtitle_copy_anchor(cx))
            .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, _| {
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
                cx.listener(|this, _, _, _| this.subtitle_text.borrow_mut().block_click = false),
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
                if window.has_active_dialog(cx)
                    || matches!(this.page.as_str(), "writing" | "sentences")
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
                    this.handle(Action::Models(this.value("local_model", cx)), window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CancelTask, window, cx| {
                this.handle(
                    if this.tasks.foreground.is_running() {
                        Action::Cancel
                    } else if this.tasks.audio_subtitles.lane.is_running() {
                        Action::CancelAudioSubtitles
                    } else {
                        Action::CancelModel
                    },
                    window,
                    cx,
                );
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
                    this.inputs["front"].update(cx, |state, cx| state.focus(window, cx));
                    cx.notify();
                    return;
                }
                this.composer_open = true;
                this.set("front", String::new(), window, cx);
                this.set("back", String::new(), window, cx);
                this.page_scroll.set_offset(Point::default());
                this.inputs["front"].update(cx, |state, cx| state.focus(window, cx));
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
                    && (this.pdf_path.is_some() || this.ebook_reading.is_some())
                {
                    this.handle(Action::PdfPage(-1), window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ReadingPageDown, window, cx| {
                if window.focused(cx) == Some(this.focus.clone())
                    && this.page == "pdf"
                    && (this.pdf_path.is_some() || this.ebook_reading.is_some())
                {
                    this.handle(Action::PdfPage(1), window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Backward, window, cx| {
                if this.page == "writing" {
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
            .size_full()
            .flex()
            .bg(design::canvas(cx))
            .text_color(cx.theme().foreground)
            .text_size(px(14.))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.handle_card_study_key(event, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                if this.handle_sentence_search_key(event, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                if this.handle_audio_arrow_key(event, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                if this.handle_video_arrow_key(event, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                if this.page == "ocr"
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
                    this.handle(Action::PasteOcrImage, window, cx);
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
                        this.handle(Action::Page(PAGES[index - 1].0.into()), window, cx);
                        return;
                    }
                    return;
                }
                if matches!(this.page.as_str(), "writing" | "sentences") {
                    return;
                }
                let subtitle_focus = this.subtitle_text.borrow().focus.clone();
                if window.focused(cx) == Some(this.focus.clone())
                    || window.focused(cx) == Some(subtitle_focus)
                {
                    if this.page == "listening"
                        && this.audio.blind.enabled
                        && !event.keystroke.modifiers.alt
                        && !event.keystroke.modifiers.shift
                    {
                        let action = match event.keystroke.key.as_str() {
                            "r" => Some(Action::AudioBlindSentence(0)),
                            "up" => Some(Action::AudioBlindSentence(-1)),
                            "down" => Some(Action::AudioBlindSentence(1)),
                            "h" => Some(if this.audio.blind.revealed.is_some() {
                                Action::AudioBlindHide
                            } else {
                                Action::AudioBlindReveal
                            }),
                            "c" => Some(Action::AudioBlindResume(false)),
                            _ => None,
                        };
                        if let Some(action) = action {
                            this.handle(action, window, cx);
                            cx.stop_propagation();
                            return;
                        }
                    }
                    match event.keystroke.key.as_str() {
                        "space" if !matches!(this.page.as_str(), "flashcard" | "discover") => {
                            this.handle(Action::Play, window, cx)
                        }
                        "right" if this.page != "listening" => this.handle(
                            if ["video", "listening"].contains(&this.page.as_str()) {
                                this.video_horizontal_action(true)
                            } else {
                                Action::Next
                            },
                            window,
                            cx,
                        ),
                        "left" if this.page != "listening" => this.handle(
                            if ["video", "listening"].contains(&this.page.as_str()) {
                                this.video_horizontal_action(false)
                            } else {
                                Action::Previous
                            },
                            window,
                            cx,
                        ),
                        "1" if !event.keystroke.modifiers.alt => {
                            this.handle(Action::Grade("again".into()), window, cx)
                        }
                        "2" if !event.keystroke.modifiers.alt => {
                            this.handle(Action::Grade("hard".into()), window, cx)
                        }
                        "3" if !event.keystroke.modifiers.alt => {
                            this.handle(Action::Grade("good".into()), window, cx)
                        }
                        _ => {}
                    }
                }
            }))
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
            .child(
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
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .cursor_pointer()
                                                .custom(
                                                    ButtonCustomVariant::new(cx)
                                                        .color(cx.theme().accent)
                                                        .foreground(cx.theme().primary)
                                                        .border(cx.theme().primary.opacity(0.45))
                                                        .hover(cx.theme().primary.opacity(0.16))
                                                        .active(cx.theme().primary.opacity(0.24)),
                                                )
                                                .tooltip(if cfg!(target_os = "macos") {
                                                    ui.text("显示或隐藏左侧导航 · ⌘B", "Mostrar u ocultar navegación · ⌘B")
                                                } else {
                                                    ui.text("显示或隐藏左侧导航 · Ctrl+B", "Mostrar u ocultar navegación · Ctrl+B")
                                                }),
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
                                                row.child(self.video_group_header_menu(cx))
                                                    .child(
                                                        self.button(
                                                            "video-star-filter",
                                                            ui.text("★ 重点复习", "★ Repasar destacadas"),
                                                            Action::VideoStarFilter,
                                                            cx,
                                                        )
                                                        .outline()
                                                        .selected(self.video.star_only),
                                                    )
                                                    .child(self.video_current_star_button(cx))
                                            })
                                            .when(
                                                self.page == "pdf"
                                                    && (self.ebook_reading.is_some()
                                                        || self.pdf_path.is_some()),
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
                    .child(page_body),
            )
            .when_some(assistant, |view, assistant| view.child(assistant))
            .when(self.page == "listening" && self.audio.note_open, |view| {
                view.child(self.audio_note_panel(window, cx))
            })
            .when(self.focus_note_open, |view| {
                view.child(self.focus_note_overlay(window, cx))
            })
            .children(self.selection_offer(window, cx))
            .children(self.feedback_view(window, cx))
            .children(self.video_part_confirmation_view(window, cx))
            .children(Root::render_dialog_layer(window, cx))
            .into_any_element()
    }
}
