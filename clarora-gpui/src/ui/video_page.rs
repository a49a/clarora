//! Video study page layout (player, subtitle sidebar, tools, and clip editor).
use crate::app_state::PART_ROW_HEIGHT;
use crate::app_state::VideoTextMode;
use crate::*;

/// Cached container for the heavy video study sidebar (subtitle list with
/// hundreds of word cells, toolbar, collection, and episode list). Caching it
/// with GPUI `Entity::cached` lets 30-60 FPS `VideoFrameSurface` ticks reuse
/// its GPU scene in sub-millisecond time without re-running Taffy/CoreText.
pub(crate) struct VideoStudyPanel {
    app: WeakEntity<AppView>,
    _app_changes: Subscription,
}

impl VideoStudyPanel {
    pub(crate) fn new(app: WeakEntity<AppView>, cx: &mut Context<Self>) -> Self {
        // The cache is only sound for frame-surface ticks that do not notify
        // AppView. Every explicit AppView change (actions, dialogs, async data)
        // must bust the cached sidebar; tick position/time redraws opt out.
        let app_entity = app
            .upgrade()
            .expect("AppView entity exists while constructing its study panel");
        let changes = cx.observe(&app_entity, |_panel, app, cx| {
            let app = app.read(cx);
            if app.suppress_video_study_panel_refresh.replace(false) {
                return;
            }
            if app.page != "video" || app.video.fullscreen {
                return;
            }
            cx.notify();
        });
        Self {
            app,
            _app_changes: changes,
        }
    }
}

impl Render for VideoStudyPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(app) = self.app.upgrade() else {
            return div().size_full().into_any_element();
        };
        let body = app.update(cx, |this, cx| {
            this.subtitle_text
                .borrow_mut()
                .begin_surface(subtitle_text_ui::Surface::Video);
            this.video_study_panel_content(window, cx)
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
            .child(body)
            .into_any_element()
    }
}

impl AppView {
    pub(crate) fn refresh_video_study_panel(&mut self, cx: &mut Context<Self>) {
        self.video_study_panel.update(cx, |_panel, cx| cx.notify());
    }

    fn video_available_width(&self, window: &Window) -> f32 {
        (f32::from(window.viewport_size().width)
            - if self.navigation_open { 224. } else { 0. }
            - if self.assistant_embedded {
                self.assistant_width
            } else {
                0.
            }
            - 32.)
            .max(300.)
    }

    pub(crate) fn finish_video_resize(&mut self) {
        if self.video.height_drag.take().is_some()
            && let Err(error) = self
                .lib
                .set_setting("video_stage_ratio", &self.video.stage_ratio.to_string())
        {
            self.report_status(FeedbackKind::Error, format!("保存视频布局失败：{error}"));
        }
        self.video.resize = None;
    }

    pub(crate) fn video_page_view(
        &mut self,
        mut content: Div,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let ui = self.ui_lang;
        if self.video_section() == app_state::VideoSection::Library {
            return content.h_full().min_h_0().child(
                div()
                    .flex()
                    .justify_center()
                    .size_full()
                    .child(self.video_directory(false, cx)),
            );
        }
        if self.video_home_visible() {
            return content
                .h_full()
                .min_h_0()
                .child(self.video_home(window, cx));
        }
        let available = self.video_content_width(window);
        let rail = self.directory_visible();
        let episodes = self.video_preview_active() && !self.preview_episodes().is_empty();
        let compact = self.video_available_width(window) < 760.;
        let overlay = self.video_available_width(window) < 860.;

        let stacked = !self.video.side_by_side || available < 780.;
        let side_width = self
            .video
            .panel_width
            .clamp(300., (available * 0.48).max(300.));
        let height = f32::from(window.viewport_size().height);
        let picture_height =
            ((available - side_width - 12.) * 9. / 16.).min((height - 397.).max(220.));
        let preview_banner = self
            .video_preview_active()
            .then(|| self.video.discover.preview_active.clone())
            .flatten();
        let mut stage = div()
            .min_w_0()
            .flex()
            .flex_col()
            .when(stacked, |v| {
                v.w_full()
                    .h(relative(self.video.stage_ratio))
                    .min_h(px(180.))
                    .flex_shrink_0()
                    .gap_1()
                    .items_center()
            })
            .when(!stacked, |v| v.gap_3())
            .when(!stacked, |v| v.flex_1().h_full())
            .id("video-left-column")
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .max_w(px(880.))
                    .flex_shrink_0()
                    .px_2()
                    .py_2()
                    .min_h(px(40.))
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .when(preview_banner.is_some(), |row| {
                        row.child(self.discover_back_button(
                            "video-preview-stop",
                            ui.text("← 返回发现", "← Volver"),
                            Action::VideoDiscoverStopPreview,
                            cx,
                        ))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .when(preview_banner.is_none(), |v| {
                                v.when_some(
                                    self.video.collection.items.iter().find(|v| {
                                        Some(&v.id) == self.video.collection.selected.as_ref()
                                            && !v.group.is_empty()
                                    }),
                                    |v, video| {
                                        v.child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .truncate()
                                                .child(video.group.clone()),
                                        )
                                    },
                                )
                            })
                            .flex_1()
                            .min_w_0()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(if let Some((_, title, _)) = &preview_banner {
                                format!("试看中 · {title}")
                            } else if let Some(part) = self
                                .video
                                .series
                                .as_ref()
                                .and_then(|s| s.current.and_then(|i| s.parts.get(i)))
                            {
                                part.title.clone()
                            } else {
                                self.media
                                    .session
                                    .path
                                    .as_ref()
                                    .filter(|_| self.media.session.is_video())
                                    .and_then(|p| p.file_name())
                                    .map(|v| v.to_string_lossy().to_string())
                                    .unwrap_or_else(|| {
                                        ui.text("视频播放器", "Reproductor de vídeo").into()
                                    })
                            }),
                    )
                    .when_some(preview_banner.clone(), |row, (watch_url, _, channel)| {
                        let open_url = watch_url.clone();
                        let detected = self.video.discover.detected_subs.get(&watch_url).copied();
                        row.when_some(detected, |row, sub| {
                            let is_official = matches!(
                                sub,
                                clarora_gpui::video_discover::DetectedSubtitles::Bilingual
                                    | clarora_gpui::video_discover::DetectedSubtitles::English
                            );
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(if is_official {
                                        cx.theme().primary.opacity(0.14)
                                    } else {
                                        cx.theme().accent
                                    })
                                    .text_xs()
                                    .text_color(if is_official {
                                        cx.theme().primary
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .child(sub.label()),
                            )
                        })
                        .child(
                            self.button(
                                "video-preview-download",
                                if clarora_gpui::video_discover::domestic::daily_article(&watch_url)
                                    || clarora_gpui::video_discover::domestic::bili(&watch_url)
                                {
                                    "导入精听"
                                } else {
                                    "下载精听"
                                },
                                Action::VideoDiscoverDownload { watch_url, channel },
                                cx,
                            )
                            .primary()
                            .disabled(self.tasks.foreground.is_running()),
                        )
                        .child(
                            Button::new("video-preview-browser")
                                .small()
                                .ghost()
                                .label("↗")
                                .tooltip("在浏览器打开原网页")
                                .on_click(move |_, _, cx| {
                                    cx.open_url(&open_url);
                                }),
                        )
                    })
                    .when(preview_banner.is_none(), |row| {
                        self.directory_controls(row, cx)
                            .child(self.video_current_star_button(cx))
                            .child(
                                self.button("video-more", "···", Action::VideoTools, cx)
                                    .ghost()
                                    .selected(self.video.tools_open)
                                    .tooltip(
                                        ui.text("字幕轨道与片段编辑", "Pistas y edición de clips"),
                                    ),
                            )
                    })
                    .when(episodes && compact, |r| {
                        r.child(
                            Button::new("show-preview-episodes")
                                .outline()
                                .label("选集")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.video.discover.episodes_overlay = true;
                                    cx.notify();
                                })),
                        )
                    })
                    .when(!rail && preview_banner.is_none(), |row| {
                        row.child(
                            div()
                                .flex()
                                .ml_auto()
                                .flex_shrink_0()
                                .child(self.resource_toggle(cx)),
                        )
                    }),
            );
        stage = stage.child(
            div()
                .flex()
                .flex_col()
                .rounded_xl()
                .overflow_hidden()
                .when(stacked, |v| {
                    v.flex_1().min_h(px(136.)).w_full().max_w(px(880.))
                })
                .when(!stacked, |v| v.flex_shrink_0())
                .bg(rgb(0x121c1c))
                .child(self.video_picture((!stacked).then_some(px(picture_height)), cx))
                .child(self.video_controls_layout(stacked && available >= 540., cx)),
        );
        if !stacked && let Some(current) = self.video_now_playing(cx) {
            stage = stage.child(current);
        }
        let study_style = if stacked {
            gpui::StyleRefinement::default()
                .w_full()
                .flex_1()
                .min_h(px(180.))
        } else {
            gpui::StyleRefinement::default()
                .w(px(side_width))
                .h_full()
                .flex_shrink_0()
        };
        let study = self.video_study_panel.clone().cached(study_style);
        let divider = div()
            .id("video-panel-resize")
            .when(stacked, |v| {
                v.w_full().h(px(14.)).cursor(CursorStyle::ResizeUpDown)
            })
            .when(!stacked, |v| {
                v.w(px(12.)).h_full().cursor(CursorStyle::ResizeLeftRight)
            })
            .flex_shrink_0()
            .hover(|v| v.bg(cx.theme().muted))
            .flex()
            .justify_center()
            .items_center()
            .child(
                div()
                    .w(px(if stacked { 48. } else { 3. }))
                    .h(px(if stacked { 4. } else { 40. }))
                    .rounded_full()
                    .bg(cx.theme().border),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, _| {
                    if stacked {
                        let height =
                            (f32::from(this.page_scroll.bounds().size.height) - 32.).max(1.);
                        this.video.height_drag =
                            Some((event.position.y, this.video.stage_ratio, height));
                    } else {
                        this.video.resize = Some((event.position.x, side_width));
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.finish_video_resize()),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.finish_video_resize()),
            );
        if self.video.tools_open && !self.video_preview_active() {
            stage = stage.child(
                self.button(
                    "video-export-srt",
                    ui.text("导出 SRT", "Exportar SRT"),
                    Action::VideoSubtitleExport,
                    cx,
                )
                .disabled(self.video.cues.is_empty()),
            );
            let mut tracks = div()
                .flex()
                .flex_col()
                .gap_2()
                .child(ui.text(
                    "字幕轨道 · 主字幕 / 第二字幕",
                    "Pistas de subtítulos · Principal y secundaria",
                ))
                .child(
                    self.surface_menu(
                        "video-external-sub",
                        self.ui_lang
                            .text("加载外部字幕", "Cargar subtítulos externos")
                            .into(),
                        self.subtitle_import_options(true)
                            .into_iter()
                            .map(|(label, action)| {
                                (label, action, false, self.tasks.video_job.is_some())
                            })
                            .collect(),
                        cx,
                    ),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(self.button(
                            "sub-off",
                            ui.text("关闭主字幕", "Ocultar subtítulos principales"),
                            Action::Subtitle(0, false),
                            cx,
                        ))
                        .child(self.button(
                            "secondary-off",
                            ui.text("关闭第二字幕", "Ocultar subtítulos secundarios"),
                            Action::Subtitle(0, true),
                            cx,
                        )),
                );
            for track in &self.media.snapshot.tracks {
                if track["type"] == "sub" {
                    let key = track["id"].as_i64().unwrap_or(0);
                    let label = track["title"]
                        .as_str()
                        .or(track["lang"].as_str())
                        .unwrap_or(ui.text("字幕", "Subtítulos"));
                    tracks = tracks.child(
                        div()
                            .flex()
                            .gap_2()
                            .child(self.button(
                                format!("sub-{key}"),
                                format!("{} {label}", ui.text("主：", "Principal:")),
                                Action::Subtitle(key, false),
                                cx,
                            ))
                            .child(self.button(
                                format!("secondary-{key}"),
                                format!("{} {label}", ui.text("副：", "Secundaria:")),
                                Action::Subtitle(key, true),
                                cx,
                            )),
                    );
                }
            }
            stage = stage
                .child(tracks)
                .child(self.study_clip_editor_fields(false, "Texto del fragmento"));
        }
        content = content.h_full().min_h_0();
        let main = div()
            .flex()
            .min_w_0()
            .flex_1()
            .h_full()
            .items_start()
            .when(stacked, |v| v.flex_col())
            .child(stage)
            .child(divider)
            .child(study);
        content.child(
            div()
                .relative()
                .flex()
                .size_full()
                .flex_shrink_0()
                .child(main)
                .when(rail, |v| v.child(self.video_directory(overlay, cx)))
                .when(
                    episodes && (!compact || self.video.discover.episodes_overlay),
                    |r| r.child(self.preview_queue(compact, cx)),
                ),
        )
    }

    fn video_now_playing(&self, cx: &Context<Self>) -> Option<Div> {
        let ui = self.ui_lang;
        if self.video_preview_active() {
            if self.video.discover.preview_cues.is_empty() {
                return None;
            }
            let i = self.video.discover.preview_active_cue?;
            let cue = self.video.discover.preview_cues.get(i)?;
            let (original, translation) = subtitles::languages(std::slice::from_ref(cue));
            return Some(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_2()
                    .pb_3()
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .text_sm()
                            .child(
                                div()
                                    .text_color(cx.theme().primary)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!(
                                        "{}   {} / {}",
                                        ui.text("当前句", "Frase"),
                                        i + 1,
                                        self.video.discover.preview_cues.len()
                                    )),
                            )
                            .child(
                                div()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(clock(cue.start)),
                            ),
                    )
                    .when(!original.is_empty(), |area| {
                        area.child(
                            div()
                                .text_size(px(22.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_normal()
                                .child(original),
                        )
                    })
                    .when(!translation.is_empty(), |area| {
                        area.child(
                            div()
                                .text_base()
                                .text_color(cx.theme().muted_foreground)
                                .whitespace_normal()
                                .child(translation),
                        )
                    }),
            );
        }
        let i = self
            .media
            .session
            .video_sentence()
            .map(|s| s.index)
            .or(self.video.active)?;
        let cue = self.video.cues.get(i)?;
        let (original, translation) = subtitles::languages(std::slice::from_ref(cue));
        let blind = self.video.text_mode == VideoTextMode::Blind;
        let masked = blind || self.video_repeat_masks_english();
        let mut area = div()
            .flex()
            .flex_col()
            .gap_2()
            .px_2()
            .pb_3()
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_sm()
                    .child(
                        div()
                            .text_color(cx.theme().primary)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!(
                                "{}   {} / {}",
                                ui.text("当前句", "Frase"),
                                i + 1,
                                self.video.cues.len()
                            )),
                    )
                    .child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child(clock(cue.start)),
                    ),
            );
        if masked {
            let label = if blind {
                ui.text("盲听", "Sin texto").to_string()
            } else {
                clarora_gpui::video_repeat::lead_caption_hint(
                    Some(cue),
                    self.video_repeat_phase(),
                    ui == UiLang::Zh,
                )
                .unwrap_or_default()
            };
            area = area.child(div().text_lg().child(label));
        } else {
            let accent = design::skill_accent(cx);
            let mut line = div()
                .flex()
                .flex_wrap()
                .gap_x_1p5()
                .items_baseline()
                .text_size(px(24.))
                .line_height(px(34.))
                .font_weight(FontWeight::SEMIBOLD);
            let matches = self.skill_match_ranges(&original);
            for (j, span) in clarora_gpui::annotations::word_byte_spans(&original)
                .into_iter()
                .enumerate()
            {
                let word = div().child(original[span.clone()].to_string());
                if matches
                    .iter()
                    .any(|r| r.start < span.end && r.end > span.start)
                {
                    line = line.child(
                        self.learning_skill_word_popover(
                            format!("now-{i}-{j}"),
                            &original,
                            span,
                            word.cursor_pointer()
                                .text_color(accent)
                                .underline()
                                .text_decoration_color(accent),
                            true,
                            cx,
                        ),
                    );
                } else {
                    line = line.child(word);
                }
            }
            area = area.child(line);
            if self.video.text_mode == VideoTextMode::Bilingual && !translation.is_empty() {
                area = area.child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .text_size(px(16.))
                        .child(translation),
                );
            }
        }
        let saved = self.saved_video_sentence(cue);
        let mut actions = div().flex().items_center().flex_wrap().gap_2();
        if !masked
            && let Some(hint) = self.learning_skill_hint(&format!("video-now-{i}"), &original, cx)
        {
            actions = actions.child(hint);
        }
        actions = actions.child(div().flex_1()).child(
            self.button(
                "video-replay-current",
                ui.text("重听", "Repetir"),
                Action::VideoPlayCue(i),
                cx,
            )
            .outline(),
        );
        if !masked {
            actions = actions
                .child(if saved.is_empty() {
                    self.button(
                        format!("video-cue-save-{i}"),
                        ui.text("☆ 收藏闪卡", "Guardar tarjeta"),
                        Action::VideoSaveCue(i),
                        cx,
                    )
                    .outline()
                    .disabled(self.tasks.foreground.is_running() || original.trim().is_empty())
                } else {
                    self.button(
                        format!("video-cue-saved-{i}"),
                        ui.text("★ 已收藏", "Guardada"),
                        Action::SavedClips(saved),
                        cx,
                    )
                    .selected(true)
                })
                .child(
                    self.button(
                        "video-current-ask",
                        ui.text("✦ 问 AI", "✦ Preguntar"),
                        Action::VideoAsk(video_qa::Scope::Cue(i)),
                        cx,
                    )
                    .outline(),
                )
                .child(self.surface_menu(
                    "video-current-options",
                    "···".into(),
                    vec![
                        (
                            ui.text("复制本句", "Copiar frase").into(),
                            Action::VideoCopySubtitle(Some(i)),
                            false,
                            false,
                        ),
                        (
                            ui.text("A–B 精听工具", "Controles A–B").into(),
                            Action::VideoPrecision,
                            self.video.precision,
                            false,
                        ),
                    ],
                    cx,
                ));
        }
        Some(area.child(actions))
    }

    fn video_sentence_row(
        &self,
        i: usize,
        stacked: bool,
        focus: Option<usize>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(cue) = self.video.cues.get(i) else {
            return div().into_any_element();
        };
        let active = Some(i) == self.video.active;
        let saved = self.saved_video_sentence(cue);
        let masked = self.video.text_mode == VideoTextMode::Blind;
        let phase = if self
            .media
            .session
            .video_sentence()
            .is_some_and(|session| session.index == i)
        {
            self.video_repeat_phase()
        } else {
            clarora_gpui::video_repeat::RepeatPhase::Normal
        };
        let ui = self.ui_lang;
        let emphasis = stacked && self.video.follow && focus == Some(i);
        let mut body = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .when(stacked, |v| v.text_center())
            .when(stacked && !active, |v| {
                v.text_color(if focus.is_some_and(|n| n.abs_diff(i) > 1) {
                    cx.theme().muted_foreground
                } else {
                    cx.theme()
                        .foreground
                        .blend(cx.theme().muted_foreground.opacity(0.4))
                })
            });
        if masked {
            body = body
                .text_color(cx.theme().muted_foreground)
                .child("• • • • •");
        } else if let Some(hint) = clarora_gpui::video_repeat::lead_caption_hint(
            Some(cue),
            phase,
            self.ui_lang == UiLang::Zh,
        ) {
            body = body.text_sm().text_color(cx.theme().primary).child(hint);
        } else {
            let font = if emphasis {
                22.
            } else if stacked {
                17.
            } else {
                15.
            };
            body = body.child(
                div()
                    .when(emphasis, |v| v.font_weight(FontWeight::SEMIBOLD))
                    .child(self.video_cue_text(i, cue, font, stacked, cx)),
            );
            if self.video.text_mode == VideoTextMode::Bilingual
                && !subtitles::languages(std::slice::from_ref(cue)).1.is_empty()
            {
                body = body.child(
                    div()
                        .text_sm()
                        .when(stacked, |v| {
                            v.text_size(px(if emphasis { 16. } else { 14. }))
                        })
                        .text_color(cx.theme().muted_foreground)
                        .child(self.subtitle_fragment(
                            subtitle_text_ui::Surface::Video,
                            i,
                            None,
                            cx,
                        )),
                );
            }
            body = body.children(self.video_cue_annotations(i, cx));
        }
        let reveal = !masked && !phase.masks_english();
        let starred = !saved.is_empty();
        let tools = div()
            .id(("video-row-tools", i))
            .flex()
            .items_center()
            .justify_center()
            .gap_1()
            .flex_wrap()
            .on_click(|_, _, cx| cx.stop_propagation())
            .when(stacked, |v| {
                v.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(clock(cue.start)),
                )
            })
            .child(
                self.button(
                    format!("video-replay-{i}"),
                    "↻",
                    Action::VideoPlayCue(i),
                    cx,
                )
                .ghost()
                .tooltip(ui.text("重听本句", "Repetir frase")),
            )
            .when(reveal, |v| {
                v.child(
                    self.button(
                        format!("video-row-save-{i}"),
                        if starred { "★" } else { "☆" },
                        if starred {
                            Action::SavedClips(saved)
                        } else {
                            Action::VideoSaveCue(i)
                        },
                        cx,
                    )
                    .ghost()
                    .when(starred, |b| b.text_color(design::star_accent(cx)))
                    .tooltip(if starred {
                        ui.text("管理收藏", "Gestionar guardados")
                    } else {
                        ui.text("收藏本句为闪卡", "Guardar frase como tarjeta")
                    })
                    .disabled(self.tasks.foreground.is_running()),
                )
                .child(
                    self.button(
                        format!("video-row-note-{i}"),
                        ui.text("批注", "Nota"),
                        Action::VideoAnnotate(i),
                        cx,
                    )
                    .ghost(),
                )
                .child(
                    self.button(
                        format!("video-row-ask-{i}"),
                        ui.text("✦ 问 AI", "✦ Preguntar"),
                        Action::VideoAsk(video_qa::Scope::Cue(i)),
                        cx,
                    )
                    .ghost(),
                )
                .child(self.surface_menu(
                    format!("video-row-more-{i}"),
                    "···".into(),
                    vec![
                        (
                            ui.text("复制本句", "Copiar frase").into(),
                            Action::VideoCopySubtitle(Some(i)),
                            false,
                            false,
                        ),
                        (
                            ui.text("A–B 精听工具", "Controles A–B").into(),
                            Action::VideoPrecision,
                            self.video.precision,
                            false,
                        ),
                    ],
                    cx,
                ))
                .when(stacked && active, |v| {
                    v.children(self.learning_skill_hint(
                        &format!("video-cue-{i}"),
                        &clarora_gpui::annotations::cue_original(cue),
                        cx,
                    ))
                })
            })
            .when(!active && !starred, |v| {
                v.invisible().group_hover("video-row", |v| v.visible())
            });
        div()
            .id(("video-cue", i))
            .group("video-row")
            .w_full()
            .px_3()
            .py(px(if stacked { 4. } else { 8. }))
            .rounded_lg()
            .flex()
            .gap_2()
            .cursor_pointer()
            .when(!stacked, |v| {
                v.border_l_2()
                    .border_color(if active {
                        cx.theme().primary
                    } else {
                        cx.theme().background
                    })
                    .when(active, |v| v.bg(cx.theme().accent))
                    .child(
                        div()
                            .w(px(38.))
                            .flex_shrink_0()
                            .pt_1()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(clock(cue.start)),
                    )
            })
            .child(body.child(tools))
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.subtitle_dragged() {
                    cx.stop_propagation();
                    return;
                }
                this.handle(Action::VideoPlayCue(i), window, cx)
            }))
            .into_any_element()
    }
    pub(crate) fn video_study_panel_content(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let ui = self.ui_lang;
        let width = self.video_content_width(window);
        let stacked = !self.video.side_by_side || width < 780.;
        let inline = !self.video_preview_active()
            && stacked
            && width
                >= match (self.video.transcript_open, ui) {
                    (false, UiLang::Zh) => 540.,
                    (true, UiLang::Zh) => 710.,
                    (false, UiLang::Es) => 720.,
                    (true, UiLang::Es) => 940.,
                };
        let tabs = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .flex_wrap()
            .px_3()
            .gap_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .children(
                [
                    (
                        "video-tab-0",
                        ui.text("逐句", "Frases"),
                        Action::VideoTranscriptMode(false),
                        !self.video.transcript_open,
                    ),
                    (
                        "video-subtitles-mode-english",
                        ui.text("全文", "Texto"),
                        Action::VideoTranscriptMode(true),
                        self.video.transcript_open,
                    ),
                ]
                .into_iter()
                .map(|(id, title, action, active)| {
                    div()
                        .py_2()
                        .border_b_2()
                        .border_color(if active {
                            cx.theme().primary
                        } else {
                            gpui::transparent_black()
                        })
                        .child(
                            self.button(id, title, action, cx)
                                .ghost()
                                .px_1()
                                .h(px(32.))
                                .when(active, |b| b.text_color(cx.theme().primary)),
                        )
                }),
            );
        let tabs = tabs.when(inline, |v| {
            v.child(div().flex_1())
                .child(self.video_toolbar_layout(true, cx))
        });
        let mut study = div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .when(!stacked, |v| v.border_l_1())
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(tabs);
        if self.video_preview_active() {
            study = study.child(self.video_preview_transcript(cx));
        } else {
            let app = cx.weak_entity();
            self.video.scroll.set_scroll_handler(move |_, _, cx| {
                let _ = app.update(cx, |this, cx| {
                    if this.video.follow {
                        this.video.follow = false;
                        cx.notify();
                    }
                });
            });
            let follow = self.video.follow
                && !self.has_subtitle_selection()
                && !self.subtitle_text.borrow().selecting_video()
                && !self.video.precision;
            let focused = self.video.center.focused(self.video.active, follow);
            let transcript = centered_list(
                &self.video.center,
                self.video.scroll.clone(),
                follow,
                self.video.active,
                cx.processor(move |this, i: usize, _, cx| {
                    this.video_sentence_row(i, stacked, focused, cx)
                }),
            )
            .flex_1()
            .min_h_0()
            .w_full();
            if !inline {
                study = study.child(self.video_subtitle_toolbar(cx));
            }
            if let Some(editor) = self.video_annotation_editor(cx) {
                study = study.child(
                    div()
                        .id("video-note-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(editor),
                );
                return study;
            }
            if self.video.transcript_open
                && (self.video.text_mode == VideoTextMode::Blind
                    || self.video_repeat_masks_english())
            {
                study =
                    study.child(div().p_4().text_color(cx.theme().muted_foreground).child(
                        ui.text("当前练习已隐藏英文全文", "Texto oculto durante la práctica"),
                    ));
            } else if self.video.transcript_open {
                study = study.child(
                    div().flex_1().min_h_0().flex().justify_center().child(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .max_w(px(780.))
                            .child(self.video_transcript_view(window, cx)),
                    ),
                );
            } else if self.video.cues.is_empty() {
                study = study.child(
                                div()
                                    .p_5()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(
                                        ui.text("先生成或导入英文字幕，再逐句播放、复制全文或向 AI 提问。", "Genera o importa subtítulos para reproducir frase a frase, copiar la transcripción o preguntar a la IA."),
                                    ),
                            );
            } else {
                study = study.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .px_2()
                        .min_h_0()
                        .flex_1()
                        .child(transcript.max_w(px(780.))),
                );
            }
        }
        study
    }
}
mod directory;
mod home;
pub(crate) use home::HomeFilter;
