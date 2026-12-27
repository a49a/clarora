//! Video workspace renders cached player and subtitle state.
use super::*;
use clarora_gpui::media::SEEK_STEP;

pub(super) struct VideoFrameSurface {
    frame: Option<std::sync::Arc<RenderImage>>,
    rendered: clarora_gpui::render_images::RenderedImages,
}

impl VideoFrameSurface {
    pub(super) fn new() -> Self {
        Self {
            frame: None,
            rendered: Default::default(),
        }
    }

    pub(super) fn set_frame(
        &mut self,
        frame: Option<std::sync::Arc<RenderImage>>,
        notify: bool,
        cx: &mut Context<Self>,
    ) {
        let same = match (&self.frame, &frame) {
            (Some(a), Some(b)) => a.id == b.id,
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.frame = frame;
        if notify {
            cx.notify();
        }
    }

    pub(super) fn clear(&mut self, cx: &mut Context<Self>) {
        self.frame = None;
        self.rendered.clear(cx);
    }
}

impl Render for VideoFrameSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.rendered.retain(self.frame.clone(), window, cx);
        div().absolute().top_0().left_0().size_full().when_some(
            self.frame.clone(),
            |view, image| {
                view.child(
                    img(image)
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
            },
        )
    }
}

impl AppView {
    pub(super) fn video_timeline(&self, cx: &Context<Self>) -> impl IntoElement {
        let bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let paint_bounds = bounds.clone();
        let drag_bounds = bounds.clone();
        let duration = self.media.snapshot.duration;
        let ratio = if duration.is_finite() && duration > 0. {
            (self.media.snapshot.position / duration).clamp(0., 1.) as f32
        } else {
            0.
        };
        let listening = self.page == "listening";
        let sentence_range = if listening {
            self.media.session.audio_sentence()
        } else {
            self.media.session.video_sentence()
        }
        .map(|session| session.range);
        let loop_range = sentence_range.or_else(|| {
            self.media
                .session
                .loop_a
                .zip(self.media.session.loop_b)
                .filter(|(a, b)| b > a)
        });
        let markers = loop_range
            .map(|(a, b)| [Some(a), Some(b)])
            .unwrap_or([self.media.session.loop_a, self.media.session.loop_b]);
        let color: Hsla = if self.page == "listening" {
            cx.theme().primary
        } else {
            rgb(0x6ab397).into()
        };
        let background: Hsla = if self.page == "listening" {
            cx.theme().border
        } else {
            rgb(0x343d39).into()
        };
        div()
            .id("video-timeline")
            .w_full()
            .h(px(20.))
            .cursor_pointer()
            .child(
                canvas(
                    move |area, _, _| paint_bounds.set(area),
                    move |area, _, window, _| {
                        let width = f32::from(area.size.width);
                        let y = area.top() + px(8.);
                        window.paint_quad(fill(
                            Bounds::new(point(area.left(), y), size(area.size.width, px(4.))),
                            background,
                        ));
                        if duration > 0. {
                            if let Some((a, b)) = loop_range {
                                let left = (a / duration).clamp(0., 1.) as f32 * width;
                                let right = (b / duration).clamp(0., 1.) as f32 * width;
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(area.left() + px(left), y - px(3.)),
                                        size(px(right - left), px(10.)),
                                    ),
                                    rgb(0x3c7260),
                                ));
                            }
                            for (index, time) in markers
                                .into_iter()
                                .enumerate()
                                .filter_map(|(i, t)| t.map(|t| (i, t)))
                            {
                                let x =
                                    (time / duration).clamp(0., 1.) as f32 * (width - 2.).max(0.);
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(area.left() + px(x), y - px(4.)),
                                        size(px(2.), px(12.)),
                                    ),
                                    if listening {
                                        clip_selection_ui::edge_color(index == 0)
                                    } else {
                                        rgb(0xe7bd7b)
                                    },
                                ));
                            }
                        }
                        window.paint_quad(fill(
                            Bounds::new(point(area.left(), y), size(px(width * ratio), px(4.))),
                            color,
                        ));
                        window.paint_quad(fill(
                            Bounds::new(
                                point(area.left() + px((width - 8.).max(0.) * ratio), y - px(2.)),
                                size(px(8.), px(8.)),
                            ),
                            color,
                        ));
                    },
                )
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let area = bounds.get();
                    if area.size.width > px(0.) && duration.is_finite() && duration > 0. {
                        this.video.seek_dragging = true;
                        this.video.seek_drag_target = None;
                        let time = ((event.position.x - area.left()) / area.size.width)
                            .clamp(0., 1.) as f64
                            * duration;
                        this.handle(
                            if this.page == "video" {
                                Action::VideoTimelineSeek(time)
                            } else {
                                Action::SeekTo(time)
                            },
                            window,
                            cx,
                        );
                    }
                }),
            )
            .on_mouse_move(
                cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                    let area = drag_bounds.get();
                    if this.video.seek_dragging
                        && event.dragging()
                        && area.size.width > px(0.)
                        && duration.is_finite()
                        && duration > 0.
                    {
                        let time = ((event.position.x - area.left()) / area.size.width)
                            .clamp(0., 1.) as f64
                            * duration;
                        this.handle(
                            if this.page == "video" {
                                Action::VideoTimelineSeek(time)
                            } else {
                                Action::SeekTo(time)
                            },
                            window,
                            cx,
                        );
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.video.seek_dragging = false;
                    this.video.seek_drag_target = None;
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.video.seek_dragging = false;
                    this.video.seek_drag_target = None;
                }),
            )
    }
    pub(super) fn video_frame_path(&self) -> Option<PathBuf> {
        let path = self.media.session.path.as_ref()?;
        let visible = match (self.page.as_str(), self.media.session.owner()?) {
            ("video", PlaybackOwner::Video) => self.video.path.as_ref() == Some(path),
            ("flashcard" | "discover", PlaybackOwner::Card { kind, id }) => {
                kind == "video"
                    && self.current_card().is_some_and(|card| {
                        card.kind == kind.as_str()
                            && card.id == id.as_str()
                            && Path::new(&card.media) == path
                    })
            }
            _ => false,
        };
        visible.then(|| path.clone())
    }
    pub(super) fn video_viewport_probe(&self, cx: &Context<Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        let expected = self.video_frame_path();
        canvas(
            move |bounds, window, cx| {
                let scale = window.scale_factor();
                let width = (f32::from(bounds.size.width) * scale).ceil().max(0.) as u32;
                let height = (f32::from(bounds.size.height) * scale).ceil().max(0.) as u32;
                let _ = view.update(cx, |this, _| {
                    if expected.is_some() && this.video_frame_path() == expected {
                        this.media
                            .player
                            .set_video_target(width, height, width > 0 && height > 0);
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
    pub(super) fn video_is_active(&self) -> bool {
        self.media.session.owner() == Some(&PlaybackOwner::Video)
            && self.video.path.as_ref().is_some_and(|p| {
                self.media.session.path.as_ref() == Some(p)
                    && self.media.snapshot.path == p.to_string_lossy()
            })
    }
    pub(super) fn video_active_caption(&self, active: bool) -> String {
        let ui = self.ui_lang;
        let blind_caption = if !active
            || !self.video.captions_enabled
            || self.video.caption_source == VideoCaptionSource::Hidden
        {
            None
        } else if let Some(session) = self.media.session.video_sentence()
            && let Some(total) = session.total
        {
            let blind = clarora_gpui::video_repeat::blind_plays(total);
            if blind == 0 {
                None
            } else if let Some(state) = self
                .media
                .snapshot
                .sentence_repeat
                .as_ref()
                .filter(|state| state.request_id == session.request_id && !state.finished)
            {
                (state.current_play <= blind).then(|| match ui {
                    UiLang::Zh => format!("盲听 {}/{}", state.current_play, blind),
                    UiLang::Es => {
                        format!("Escucha sin subtítulos {}/{}", state.current_play, blind)
                    }
                })
            } else {
                Some(ui.text("盲听", "Escucha sin subtítulos").into())
            }
        } else {
            None
        };
        if let Some(caption) = blind_caption {
            caption
        } else if !active
            || !self.video.captions_enabled
            || self.media.snapshot.subtitle_is_bitmap
            || self.video.caption_source == VideoCaptionSource::Hidden
        {
            String::new()
        } else if self.video.caption_source == VideoCaptionSource::Track {
            self.media.snapshot.subtitle.clone()
        } else {
            self.video
                .active
                .and_then(|i| self.video.cues.get(i))
                .map(|cue| cue.text.clone())
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| self.media.snapshot.subtitle.clone())
        }
    }
    fn video_current_original_cue(&self, active: bool) -> Option<&Cue> {
        if !active
            || !self.video.captions_enabled
            || self.media.snapshot.subtitle_is_bitmap
            || self.video.caption_source != VideoCaptionSource::Transcript
            || self.video_repeat_blind()
        {
            return None;
        }
        self.video
            .active
            .and_then(|index| self.video.cues.get(index))
    }
    pub(super) fn video_picture(
        &self,
        height: Option<Pixels>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let ui = self.ui_lang;
        let active = self.video_is_active();
        let state = &self.media.snapshot;
        let audio_only = active
            && state.tracks.iter().any(|track| track["type"] == "audio")
            && !state
                .tracks
                .iter()
                .any(|track| track["type"] == "video" && track["albumart"] != true);
        let frame = state.frame.clone().filter(|_| active && !audio_only);
        let message = if !active {
            ui.text(
                "导入或选择视频后开始学习",
                "Importa o selecciona un vídeo para estudiar",
            )
        } else if audio_only {
            ui.text(
                "此文件只有声音或封面，没有可播放的视频画面。",
                "Este archivo tiene audio o portada, pero no imagen de vídeo reproducible.",
            )
        } else if !state.error.is_empty() {
            ui.text(
                "无法显示视频画面。",
                "No se puede mostrar la imagen del vídeo.",
            )
        } else if state.eof {
            ui.text("播放已结束", "Reproducción finalizada")
        } else {
            ui.text("正在等待视频画面…", "Esperando la imagen del vídeo…")
        };
        let active_caption = self.video_active_caption(active);
        let caption_skill_hint = if active_caption.is_empty() {
            None
        } else {
            self.video_current_original_cue(active).and_then(|cue| {
                let original = clarora_gpui::annotations::cue_original(cue);
                if original.trim().is_empty() {
                    None
                } else {
                    self.learning_skill_hint(
                        &format!("video-player-{}", cue.start.to_bits()),
                        &original,
                        cx,
                    )
                }
            })
        };
        let caption_skill_context = if active_caption.is_empty() {
            None
        } else {
            self.video_current_original_cue(active).and_then(|cue| {
                let original = clarora_gpui::annotations::cue_original(cue);
                let offset = active_caption.find(&original)?;
                let ranges = self
                    .skill_match_ranges(&original)
                    .into_iter()
                    .filter(|range| {
                        let start = offset.checked_add(range.start);
                        let end = offset.checked_add(range.end);
                        match (start, end) {
                            (Some(start), Some(end)) => {
                                start < end
                                    && end <= active_caption.len()
                                    && active_caption.is_char_boundary(start)
                                    && active_caption.is_char_boundary(end)
                            }
                            _ => false,
                        }
                    })
                    .collect::<Vec<_>>();
                (!ranges.is_empty()).then_some((cue.start.to_bits(), original, offset, ranges))
            })
        };
        let caption_skill_color = design::skill_accent(cx);
        let caption_element = if let Some((cue_bits, original, offset, orig_ranges)) =
            caption_skill_context
        {
            let mut lines_el = div().flex().flex_col().items_center().gap_0p5().w_full();
            let mut line_offset = 0usize;
            for (line_idx, line_str) in active_caption.split('\n').enumerate() {
                let line_start = line_offset;
                let line_end = line_start + line_str.len();
                line_offset = line_end + 1;
                let line_hits: Vec<(usize, usize, std::ops::Range<usize>)> = orig_ranges
                    .iter()
                    .filter_map(|orig_range| {
                        let abs_start = (offset + orig_range.start).max(line_start);
                        let abs_end = (offset + orig_range.end).min(line_end);
                        let rel_start = abs_start.saturating_sub(line_start);
                        let rel_end = abs_end.saturating_sub(line_start);
                        if rel_start < rel_end
                            && line_str.is_char_boundary(rel_start)
                            && line_str.is_char_boundary(rel_end)
                        {
                            Some((rel_start, rel_end, orig_range.clone()))
                        } else {
                            None
                        }
                    })
                    .collect();
                if line_hits.is_empty() {
                    lines_el = lines_el.child(div().child(line_str.to_string()));
                    continue;
                }
                let mut row = div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .items_baseline()
                    .w_full();
                let mut cursor = 0usize;
                for (hit_idx, (rel_start, rel_end, orig_range)) in line_hits.into_iter().enumerate()
                {
                    if rel_start > cursor {
                        row = row.child(line_str[cursor..rel_start].to_string());
                    }
                    let phrase_trigger = div()
                        .cursor_pointer()
                        .underline()
                        .text_decoration_2()
                        .text_decoration_color(caption_skill_color)
                        .hover(move |style| {
                            style.bg(caption_skill_color.opacity(0.24)).rounded_sm()
                        })
                        .child(line_str[rel_start..rel_end].to_string());
                    let popover_id = format!("video-caption-skill-{cue_bits}-{line_idx}-{hit_idx}");
                    row = row.child(self.learning_skill_word_popover(
                        popover_id,
                        &original,
                        orig_range,
                        phrase_trigger,
                        true,
                        cx,
                    ));
                    cursor = rel_end;
                }
                if cursor < line_str.len() {
                    row = row.child(line_str[cursor..].to_string());
                }
                lines_el = lines_el.child(row);
            }
            lines_el.into_any_element()
        } else {
            active_caption.clone().into_any_element()
        };
        let has_caption = !active_caption.is_empty();
        div()
            .relative()
            .w_full()
            .id("video-picture")
            .when(active, |view| view.cursor_pointer())
            .when_some(height, |view, height| view.h(height).flex_shrink_0())
            .when(height.is_none(), |view| view.flex_1().min_h_0())
            .overflow_hidden()
            .bg(rgb(0x090e0c))
            .child(self.video_viewport_probe(cx))
            .when(frame.is_some(), |v| {
                // Dedicated lightweight entity owns per-frame image painting so
                // 30-60 FPS decoded video frames never rebuild the full AppView tree.
                v.child(self.video_frame_surface.clone())
            })
            .when(frame.is_none(), |v| {
                v.child(
                    div()
                        .size_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .text_color(rgb(0x9bafa4))
                        .px_4()
                        .text_center()
                        .child(message)
                        .when(!active, |notice| {
                            notice.child(
                                self.button(
                                    "video-picture-import",
                                    ui.text("＋ 导入视频", "＋ Importar vídeo"),
                                    Action::VideoImport,
                                    cx,
                                )
                                .primary()
                                .disabled(self.tasks.foreground.is_running()),
                            )
                        }),
                )
            })
            .when(has_caption, |v| {
                let caption_size = f32::from(self.video.subtitle_size);
                // Keep the bilingual caption clear of the control bar at the
                // bottom of the player. Four lines are enough for a wrapped
                // English sentence plus its Chinese translation; the previous
                // 3.8-line cap cut the last line in half on smaller players.
                let caption_line = (caption_size * 1.4).round();
                let caption_max = caption_line * 4. + 24.;
                v.child(
                    div()
                        .absolute()
                        .bottom_2()
                        .left_2()
                        .right_2()
                        .px_4()
                        .py_2()
                        .rounded_lg()
                        .id("video-current-caption")
                        .max_h(px(caption_max))
                        .overflow_y_scroll()
                        .bg(rgba(0x050a08d9))
                        .text_color(rgb(0xffffff))
                        .text_size(px(caption_size))
                        .line_height(px(caption_line))
                        .text_center()
                        .child(caption_element)
                        .when_some(caption_skill_hint, |v, hint| {
                            v.child(div().mt_1().flex().justify_center().child(hint))
                        }),
                )
            })
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                if !event.standard_click() || this.page != "video" || window.has_active_dialog(cx) {
                    this.video.picture_click = None;
                    return;
                }
                let Some(path) = this.video.path.clone().filter(|path| {
                    this.media.session.owner() == Some(&PlaybackOwner::Video)
                        && this.media.session.path.as_ref() == Some(path)
                        && this.media.player.snapshot().path == path.to_string_lossy()
                }) else {
                    this.video.picture_click = None;
                    return;
                };
                cx.stop_propagation();
                window.focus(&this.focus, cx);
                match event.click_count() {
                    1 => {
                        if this.toggle_pending_video_start() {
                            this.video.picture_click = Some(path);
                            cx.notify();
                            return;
                        }
                        let paused = this.media.player.snapshot().paused;
                        this.clear_finished_video_sentence_repeat();
                        this.video.picture_click = Some(path);
                        this.media
                            .player
                            .set("pause", if paused { "no" } else { "yes" });
                    }
                    2 => {
                        if this.video.picture_click.take().as_ref() == Some(&path) {
                            // Undo the first click without relying on the 50 ms UI snapshot.
                            if !this.toggle_pending_video_start() {
                                this.media.player.command(["cycle", "pause"]);
                            }
                        }
                        this.handle(Action::VideoFullscreen, window, cx);
                    }
                    _ => this.video.picture_click = None,
                }
                cx.notify();
            }))
    }
    pub(super) fn fullscreen_video(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        div()
            .id("video-fullscreen")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x090e0c))
            .track_focus(&self.focus)
            .key_context("VideoFullscreen")
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.handle_video_arrow_key(event, window, cx) {
                    cx.stop_propagation();
                }
            }))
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
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.subtitle_drag_update(event, cx);
                if event.dragging()
                    && this
                        .assistant
                        .press
                        .is_some_and(|p| (event.position - p).magnitude() >= 4.)
                {
                    this.assistant.dragging = true;
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleAssistant, window, cx| {
                this.handle(Action::Assistant, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &AskAi, window, cx| this.handle(Action::Chat, window, cx)),
            )
            .on_action(cx.listener(|this, _: &QuoteSelectedText, window, cx| {
                this.offer_assistant_selection(point(px(400.), px(120.)), window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleVideoFullscreen, window, cx| {
                this.handle(Action::VideoFullscreen, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ExitVideoFullscreen, window, cx| {
                this.handle(
                    if this.video.part_confirmation.is_some() {
                        Action::VideoCancelPart
                    } else {
                        Action::VideoExitFullscreen
                    },
                    window,
                    cx,
                )
            }))
            .on_action(cx.listener(|this, _: &FullscreenPlayPause, window, cx| {
                if window.focused(cx).is_some_and(|focus| {
                    focus == this.focus || focus == this.subtitle_text.borrow().focus
                }) {
                    this.handle(Action::Play, window, cx)
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_1()
                    .flex_shrink_0()
                    .text_color(rgb(0xb9c9c1))
                    .child(
                        div().flex_1().min_w_0().text_xs().truncate().child(
                            self.media
                                .session
                                .path
                                .as_ref()
                                .and_then(|p| p.file_name())
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_default(),
                        ),
                    )
                    .child(self.computer_focus_control(cx))
                    .child(self.transport_button(
                        "fullscreen-assistant",
                        ui.text("✦ 学习助手", "✦ Asistente de estudio"),
                        Action::Assistant,
                        cx,
                    ))
                    .child(self.transport_button(
                        "exit-video-fullscreen",
                        ui.text("退出全屏 · Esc", "Salir de pantalla completa · Esc"),
                        Action::VideoExitFullscreen,
                        cx,
                    )),
            )
            .child(self.focus_timer_bar(window, cx))
            .children(self.subtitle_task_banner(cx))
            .child(self.video_picture(None, cx))
            .child(self.video_controls(cx))
            .into_any_element()
    }
    pub(super) fn video_controls(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let valid_loop = self.study_loop_valid();
        let current_cue = self.video_repeat_cue();
        let repeat_label = if let Some(session) = self.media.session.video_sentence() {
            if let Some(total) = session.total {
                let mode = match ui {
                    UiLang::Zh => clarora_gpui::video_repeat::label(total),
                    UiLang::Es => format!("{total} vueltas por frase"),
                };
                match self
                    .media
                    .snapshot
                    .sentence_repeat
                    .as_ref()
                    .filter(|state| state.request_id == session.request_id)
                {
                    Some(state) if state.finished => match ui {
                        UiLang::Zh => format!("{mode} · 本句完成 ▾"),
                        UiLang::Es => format!("{mode} · Frase completada ▾"),
                    },
                    Some(state) => {
                        let blind = clarora_gpui::video_repeat::blind_plays(total);
                        let captions_off = !self.video.captions_enabled
                            || self.video.caption_source == VideoCaptionSource::Hidden;
                        if blind > 0 && captions_off {
                            match ui {
                                UiLang::Zh => {
                                    format!("{mode} · 第 {} 遍 · 字幕已关 ▾", state.current_play)
                                }
                                UiLang::Es => format!(
                                    "{mode} · Vuelta {} · Subtítulos desactivados ▾",
                                    state.current_play
                                ),
                            }
                        } else if blind > 0 && state.current_play <= blind {
                            match ui {
                                UiLang::Zh => {
                                    format!("{mode} · 第 {} 遍 · 无字幕 ▾", state.current_play)
                                }
                                UiLang::Es => format!(
                                    "{mode} · Vuelta {} · Sin subtítulos ▾",
                                    state.current_play
                                ),
                            }
                        } else if blind > 0 {
                            match ui {
                                UiLang::Zh => {
                                    format!("{mode} · 第 {} 遍 · 字幕 ▾", state.current_play)
                                }
                                UiLang::Es => format!(
                                    "{mode} · Vuelta {} · Con subtítulos ▾",
                                    state.current_play
                                ),
                            }
                        } else {
                            match ui {
                                UiLang::Zh => format!("{mode} · 第 {} 遍 ▾", state.current_play),
                                UiLang::Es => format!("{mode} · Vuelta {} ▾", state.current_play),
                            }
                        }
                    }
                    None => match ui {
                        UiLang::Zh => format!("{mode} · 准备中 ▾"),
                        UiLang::Es => format!("{mode} · Preparando ▾"),
                    },
                }
            } else {
                ui.text("单句循环 ▾", "Repetir frase ▾").into()
            }
        } else if let Some(total) = self.video.sentence_repeat {
            let mode = match ui {
                UiLang::Zh => clarora_gpui::video_repeat::label(total),
                UiLang::Es => format!("{total} vueltas por frase"),
            };
            if self.video.cues.is_empty() {
                match ui {
                    UiLang::Zh => format!("{mode} · 等待字幕 ▾"),
                    UiLang::Es => format!("{mode} · Esperando subtítulos ▾"),
                }
            } else {
                match ui {
                    UiLang::Zh => format!("{mode} · 准备中 ▾"),
                    UiLang::Es => format!("{mode} · Preparando ▾"),
                }
            }
        } else {
            let mode = match self.media.session.mode {
                PlaybackMode::Track => ui.text("单集循环", "Repetir vídeo"),
                PlaybackMode::Ab => ui.text("A–B 循环", "Repetir A–B"),
                _ => ui.text("正常播放", "Reproducción normal"),
            };
            if self.video.pending_start.is_some() {
                match ui {
                    UiLang::Zh => format!("{mode} · 定位中 ▾"),
                    UiLang::Es => format!("{mode} · Buscando ▾"),
                }
            } else {
                format!("{mode} ▾")
            }
        };
        let sentence_options = vec![
            (
                ui.text("单句循环 · 重播当前句", "Repetir la frase actual")
                    .into(),
                Action::VideoSentenceRepeat(None, None),
                self.media
                    .session
                    .video_sentence()
                    .is_some_and(|s| s.total.is_none()),
                current_cue.is_none(),
            ),
            (
                ui.text("每句三遍 · 自动下一句", "Tres vueltas por frase")
                    .into(),
                Action::VideoSentenceRepeat(None, Some(3)),
                self.video.sentence_repeat == Some(3),
                self.video.path.is_none(),
            ),
            (
                ui.text(
                    "每句四遍 · 前两遍无字幕",
                    "Cuatro vueltas · Primeras dos sin subtítulos",
                )
                .into(),
                Action::VideoSentenceRepeat(None, Some(4)),
                self.video.sentence_repeat == Some(4),
                self.video.path.is_none(),
            ),
            (
                ui.text("每句五遍 · 自动下一句", "Cinco vueltas por frase")
                    .into(),
                Action::VideoSentenceRepeat(None, Some(5)),
                self.video.sentence_repeat == Some(5),
                self.video.path.is_none(),
            ),
            (
                ui.text(
                    "每句六遍 · 前三遍无字幕",
                    "Seis vueltas · Primeras tres sin subtítulos",
                )
                .into(),
                Action::VideoSentenceRepeat(None, Some(6)),
                self.video.sentence_repeat == Some(6),
                self.video.path.is_none(),
            ),
            (
                ui.text("退出逐句循环", "Desactivar repetición por frase")
                    .into(),
                Action::VideoStopSentenceRepeat,
                false,
                self.media.session.video_sentence().is_none()
                    && self.video.sentence_repeat.is_none()
                    && self.video.pending_start.is_none(),
            ),
        ];
        let mut options = [14, 16, 20, 24, 28, 32]
            .into_iter()
            .map(|size| {
                (
                    match ui {
                        UiLang::Zh => format!("字幕 {size}px"),
                        UiLang::Es => format!("Subtítulos {size} px"),
                    },
                    Action::VideoSubtitleSize(size),
                    self.video.subtitle_size == size,
                    false,
                )
            })
            .collect::<Vec<_>>();
        options.extend(
            [
                (ui.text("关闭循环", "Desactivar repetición"), 0),
                (ui.text("单集循环", "Repetir vídeo"), 1),
                (ui.text("A–B 片段循环", "Repetir fragmento A–B"), 2),
            ]
            .into_iter()
            .map(|(label, mode)| {
                (
                    label.into(),
                    Action::LoopMode(mode),
                    self.media.session.mode == PlaybackMode::from_index(mode),
                    mode == 2 && !valid_loop,
                )
            }),
        );
        options.push((
            ui.text("播完自动连播", "Reproducir siguiente automáticamente")
                .into(),
            Action::AutoNextPart,
            self.video.auto_next_part,
            false,
        ));
        options.push((
            ui.text("A–B 精听工具", "Controles del fragmento A–B")
                .into(),
            Action::VideoPrecision,
            self.video.precision,
            false,
        ));
        div()
            .flex_shrink_0()
            .px_4()
            .pt_1()
            .pb_3()
            .flex()
            .flex_col()
            .gap_1()
            .bg(rgb(0x171f1c))
            .text_color(rgb(0xe8f0eb))
            .child(self.video_timeline(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(self.player_icon(
                        "video-back",
                        "rewind",
                        match ui { UiLang::Zh => format!("后退 {SEEK_STEP} 秒 · ←"), UiLang::Es => format!("Retroceder {SEEK_STEP} s · ←") },
                        Action::Seek(-SEEK_STEP),
                        cx,
                    ))
                    .child(
                        self.player_icon(
                            "video-play",
                            if self.video_playback_paused() {
                                "play"
                            } else {
                                "pause"
                            },
                            if self.video_playback_paused() {
                                ui.text("播放 · 空格", "Reproducir · Espacio")
                            } else {
                                ui.text("暂停 · 空格", "Pausar · Espacio")
                            },
                            Action::Play,
                            cx,
                        )
                        .w(px(40.))
                        .h(px(40.))
                        .rounded_full(),
                    )
                    .child(self.player_icon(
                        "video-forward",
                        "forward",
                        match ui { UiLang::Zh => format!("前进 {SEEK_STEP} 秒 · →"), UiLang::Es => format!("Avanzar {SEEK_STEP} s · →") },
                        Action::Seek(SEEK_STEP),
                        cx,
                    ))
                    .child(div().text_xs().text_color(rgb(0xb9c9c1)).child(format!(
                        "{} / {}",
                        clock(self.media.snapshot.position),
                        clock(self.media.snapshot.duration)
                    )))
                    .child(div().flex_1())
                    .child(self.player_menu(
                        "video-sentence-repeat",
                        repeat_label,
                        sentence_options,
                        cx,
                    ))
                    .when(
                        self.media.session.video_sentence().is_some()
                            || self.video.sentence_repeat.is_some(),
                        |row| {
                            row.child(
                                self.player_menu(
                                    "video-repeat-tail",
                                    match ui { UiLang::Zh => format!("尾音 {:.2}s ▾",
                                        self.video.repeat_tail_ms as f64 / 1000.
                                    ), UiLang::Es => format!("Margen {:.2} s ▾",
                                        self.video.repeat_tail_ms as f64 / 1000.
                                    ) },
                                    [200, 350, 500, 650]
                                        .into_iter()
                                        .map(|ms| {
                                            (
                                                match ui { UiLang::Zh => format!("逐句尾音 {:.2}s", ms as f64 / 1000.), UiLang::Es => format!("Margen de frase {:.2} s", ms as f64 / 1000.) },
                                                Action::VideoRepeatTail(ms),
                                                self.video.repeat_tail_ms == ms,
                                                false,
                                            )
                                        })
                                        .collect(),
                                    cx,
                                ),
                            )
                        },
                    )
                    .child(self.study_speed_menu("video-speed", cx))
                    .child(self.sleep_timer_menu("video-sleep-timer", cx))
                    .child(self.study_volume_control(
                        "video-mute",
                        match ui {
                            UiLang::Zh => {
                                format!("音量 {:.0}% · 点击静音 / 恢复", self.media.volume)
                            }
                            UiLang::Es => {
                                format!("Volumen {:.0}% · Alternar silencio", self.media.volume)
                            }
                        },
                        true,
                        cx,
                    ))
                    .child(
                        self.transport_button(
                            "video-captions-toggle",
                            if self.video.captions_enabled {
                                ui.text("字幕：开", "Mostrar subtítulos")
                            } else {
                                ui.text("字幕：关", "Ocultar subtítulos")
                            },
                            Action::VideoCaptions,
                            cx,
                        )
                        .selected(self.video.captions_enabled),
                    )
                    .child(self.player_menu("video-options", ui.text("设置 ▾", "Ajustes ▾").into(), options, cx))
                    .child(
                        self.player_icon(
                            "video-fullscreen-toggle",
                            if self.video.fullscreen {
                                "fullscreen-exit"
                            } else {
                                "fullscreen"
                            },
                            ui.text("全屏 / 退出全屏 · F11；双击画面也可全屏", "Alternar pantalla completa · F11 o doble clic en el vídeo"),
                            Action::VideoFullscreen,
                            cx,
                        )
                        .disabled(self.media.session.path.is_none()),
                    ),
            )
            .when(self.video.precision, |v| {
                v.child(
                    div()
                        .mt_2()
                        .pt_3()
                        .border_t_1()
                        .border_color(rgb(0x34463d))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .flex_wrap()
                                .child(
                                    self.transport_button(
                                        "video-set-a",
                                        self.study_loop_mark_label(
                                            true,
                                            "A  ",
                                            ui.text("设起点", "Fijar inicio"),
                                            clip_clock,
                                        ),
                                        Action::Mark(true),
                                        cx,
                                    )
                                    .tooltip(ui.text("将当前播放位置设为 A 点", "Fijar A en la posición actual")),
                                )
                                .child(
                                    self.transport_button(
                                        "video-set-b",
                                        self.study_loop_mark_label(
                                            false,
                                            "B  ",
                                            ui.text("设终点", "Fijar fin"),
                                            clip_clock,
                                        ),
                                        Action::Mark(false),
                                        cx,
                                    )
                                    .disabled(self.media.session.loop_a.is_none())
                                    .tooltip(ui.text("将当前位置设为 B 点，自动循环此片段", "Fijar B e iniciar la repetición")),
                                )
                                .child(
                                    self.transport_button(
                                        "video-clear-loop",
                                        ui.text("清除", "Borrar"),
                                        Action::VideoClearLoop,
                                        cx,
                                    )
                                    .disabled(
                                        self.media.session.loop_a.is_none()
                                            && self.media.session.loop_b.is_none()
                                            && self.media.session.video_sentence().is_none(),
                                    ),
                                )
                                .child(div().flex_1())
                                .child(
                                    self.transport_button(
                                        "video-clip",
                                        ui.text("存为片段闪卡", "Guardar fragmento como tarjeta"),
                                        Action::Clip,
                                        cx,
                                    )
                                    .disabled(!valid_loop || self.tasks.foreground.is_running()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .flex_wrap()
                                .child(
                                    self.transport_button(
                                        "video-prev-sentence",
                                        ui.text("上一句", "Frase anterior"),
                                        Action::VideoSentence(false),
                                        cx,
                                    )
                                    .tooltip(ui.text("上一句 · Shift+←", "Frase anterior · Mayús+←"))
                                    .disabled(!self.can_move_video_sentence(false)),
                                )
                                .child(
                                    self.transport_button(
                                        "video-repeat-sentence",
                                        ui.text("重听本句", "Volver a escuchar la frase"),
                                        Action::VideoRepeatCue,
                                        cx,
                                    )
                                    .disabled(current_cue.is_none()),
                                )
                                .child(
                                    self.transport_button(
                                        "video-next-sentence",
                                        ui.text("下一句", "Frase siguiente"),
                                        Action::VideoSentence(true),
                                        cx,
                                    )
                                    .tooltip(ui.text("下一句 · Shift+→", "Frase siguiente · Mayús+→"))
                                    .disabled(!self.can_move_video_sentence(true)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(0x9bafa4))
                                        .child(ui.text("A → B 自动循环 · 进度条金色标记为边界", "Repetición A → B · Los marcadores dorados delimitan el fragmento")),
                                ),
                        ),
                )
            })
            .into_any_element()
    }
}
