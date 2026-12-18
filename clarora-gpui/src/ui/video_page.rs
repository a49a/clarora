//! Video study page layout (player, subtitle sidebar, tools, and clip editor).
use crate::app_state::PART_ROW_HEIGHT;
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

    pub(crate) fn video_page_view(
        &mut self,
        mut content: Div,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let ui = self.ui_lang;
        let available = (f32::from(window.viewport_size().width)
            - if self.navigation_open { 224. } else { 0. }
            - if self.assistant_embedded {
                self.assistant_width
            } else {
                0.
            }
            - 32.)
            .max(300.);
        let stacked = available < 780.;
        let side_width = self
            .video
            .panel_width
            .clamp(300., (available * 0.48).max(300.));
        let picture_height = if stacked {
            (available * 9. / 16.).clamp(220., 360.)
        } else {
            ((available - side_width - 12.) * 9. / 16.).clamp(260., 410.)
        };
        let board_height = picture_height + 114.;
        let mut stage = div()
            .flex_1()
            .when(stacked, |v| v.w_full().flex_none())
            .min_w_0()
            .flex()
            .flex_col()
            .rounded_2xl()
            .overflow_hidden()
            .border_1()
            .border_color(cx.theme().border)
            .bg(rgb(0x0c1612))
            .child(
                div()
                    .flex_shrink_0()
                    .px_4()
                    .py_2()
                    .bg(cx.theme().muted)
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div().flex_1().min_w_0().text_sm().truncate().child(
                            self.media
                                .session
                                .path
                                .as_ref()
                                .filter(|_| self.media.session.is_video())
                                .and_then(|p| p.file_name())
                                .map(|v| v.to_string_lossy().to_string())
                                .unwrap_or_else(|| {
                                    ui.text("视频播放器", "Reproductor de vídeo").into()
                                }),
                        ),
                    )
                    .when_some(
                        self.video
                            .series
                            .as_ref()
                            .and_then(|s| s.current.map(|i| (i, s.parts.len()))),
                        |v, (i, count)| {
                            v.child(self.button(
                                "player-parts",
                                format!("P{} / {} ▾", i + 1, count),
                                Action::VideoPanel(1),
                                cx,
                            ))
                            .child(
                                self.button(
                                    "player-prev-part",
                                    "‹",
                                    Action::SelectPart(i.saturating_sub(1)),
                                    cx,
                                )
                                .tooltip(ui.text("上一 P", "Parte anterior"))
                                .disabled(self.tasks.foreground.is_running() || i == 0),
                            )
                            .child(
                                self.button("player-next-part", "›", Action::SelectPart(i + 1), cx)
                                    .tooltip(ui.text("下一 P", "Parte siguiente"))
                                    .disabled(self.tasks.foreground.is_running() || i + 1 >= count),
                            )
                        },
                    )
                    .child({
                        let mut title_counts = std::collections::HashMap::<&str, usize>::new();
                        for item in &self.video.collection.items {
                            *title_counts.entry(item.title.as_str()).or_insert(0) += 1;
                        }
                        self.player_menu(
                            "video-collection-picker",
                            format!(
                                "{} · {}",
                                ui.text("切换收藏", "Cambiar vídeo"),
                                self.video.collection.items.len()
                            ),
                            self.video
                                .collection
                                .items
                                .iter()
                                .map(|v| {
                                    (
                                        if title_counts.get(v.title.as_str()).copied().unwrap_or(0)
                                            > 1
                                        {
                                            format!(
                                                "{} · {}",
                                                v.title,
                                                v.path
                                                    .parent()
                                                    .and_then(|p| p.file_name())
                                                    .unwrap_or_default()
                                                    .to_string_lossy()
                                            )
                                        } else {
                                            v.title.clone()
                                        },
                                        Action::VideoSelect(v.id.clone()),
                                        self.video.collection.selected.as_ref() == Some(&v.id),
                                        self.tasks.foreground.is_running()
                                            || !self.video.is_playable_cached(v),
                                    )
                                })
                                .collect(),
                            cx,
                        )
                    })
                    .child(self.button(
                        "video-more",
                        if self.video.tools_open {
                            ui.text("收起更多 ▴", "Ocultar opciones ▴")
                        } else {
                            ui.text("更多 ▾", "Más ▾")
                        },
                        Action::VideoTools,
                        cx,
                    )),
            );
        stage = stage.child(self.video_picture(Some(px(picture_height)), cx));
        stage = stage.child(self.transport(cx));
        let study_style = if stacked {
            gpui::StyleRefinement::default().w_full().h(px(480.))
        } else {
            gpui::StyleRefinement::default()
                .w(px(side_width))
                .h(px(board_height))
                .flex_shrink_0()
        };
        let study = self.video_study_panel.clone().cached(study_style);
        let divider = div()
            .id("video-panel-resize")
            .w(px(12.))
            .h(px(board_height))
            .flex_shrink_0()
            .cursor(CursorStyle::ResizeLeftRight)
            .flex()
            .justify_center()
            .items_center()
            .child(
                div()
                    .w(px(3.))
                    .h(px(40.))
                    .rounded_full()
                    .bg(cx.theme().border),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, _| {
                    this.video.resize = Some((event.position.x, side_width));
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.video.resize = None),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.video.resize = None),
            );
        content = content.child(
            div()
                .flex()
                .items_start()
                .when(stacked, |v| v.flex_col().gap_3())
                .child(stage)
                .when(!stacked, |v| v.child(divider))
                .child(study),
        );
        if self.video.tools_open {
            content = content.child(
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
            content = content
                .child(tracks)
                .child(self.study_clip_editor_fields(false, "Texto del fragmento"));
        }
        content
    }

    pub(crate) fn video_study_panel_content(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let ui = self.ui_lang;
        let count = self.video.series.as_ref().map_or(0, |s| s.parts.len());
        let tabs = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_1()
            .p_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .children(
                [
                    (
                        3,
                        format!(
                            "{} · {}",
                            ui.text("我的视频", "Mis vídeos"),
                            self.video.collection.items.len()
                        ),
                    ),
                    (
                        0,
                        format!(
                            "{} · {}",
                            ui.text("字幕", "Subtítulos"),
                            self.video.cues.len()
                        ),
                    ),
                    (1, format!("{} · {count}", ui.text("选集", "Episodios"))),
                ]
                .into_iter()
                .map(|(tab, label)| {
                    self.button(
                        format!("video-tab-{tab}"),
                        label,
                        Action::VideoPanel(tab),
                        cx,
                    )
                    .selected(self.video.tab == tab)
                    .flex_none()
                }),
            );
        let mut study = div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded_2xl()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(tabs);
        match self.video.tab {
            3 => {
                study = study.child(self.video_collection_panel(cx));
            }
            0 => {
                let transcript = centered_list(
                            &self.video.center,
                            self.video.scroll.clone(),
                            self.video.follow && !self.has_subtitle_selection(),
                            self.video.active,
                            cx.processor(move |this, i: usize, _, cx| {
                                let Some(cue) = this.video.cues.get(i) else {
                                    return div().into_any_element();
                                };
                                let active = Some(i) == this.video.active;
                                let saved = this.saved_at(false, cue.start, cue.end);
                                let (cue_front, cue_translation) =
                                    subtitles::languages(std::slice::from_ref(cue));
                                div()
                                    .id(("video-cue", i))
                                    .w_full()
                                    .px_3()
                                    .py_2()
                                    .flex()
                                    .gap_2()
                                    .cursor_pointer()
                                    .border_l_2()
                                    .border_color(if active {
                                        cx.theme().primary
                                    } else {
                                        cx.theme().background
                                    })
                                    .bg(if active {
                                        cx.theme().accent
                                    } else {
                                        cx.theme().background
                                    })
                                    .child(
                                        div()
                                            .w(px(38.))
                                            .flex_shrink_0()
                                            .pt_1()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(clock(cue.start)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(
                                                {
                                                    let masked = this.video_repeat_blind()
                                                        && this
                                                            .media
                                                            .session
                                                            .video_sentence()
                                                            .is_some_and(|session| session.index == i);
                                                    if masked {
                                                        div()
                                                            .text_sm()
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child(ui.text("盲听 · 本句字幕暂时隐藏", "Escucha sin subtítulos · Frase oculta"))
                                                            .into_any_element()
                                                    } else {
                                                        div().flex().flex_col().gap_1()
                                                            .child(this.video_cue_text(i,cue,14.,cx))
                                                            .when(!cue_translation.is_empty(),|v|v.child(div().text_sm().text_color(cx.theme().muted_foreground).child(this.subtitle_fragment(subtitle_text_ui::Surface::Video,i,None,cx))))
                                                            .into_any_element()
                                                    }
                                                },
                                            )
                                            .when_some(this.video_cue_annotations(i, cx), |column, chips| {
                                                column.child(chips)
                                            })
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap_2()
                                                    .child(
                                                        this.button(
                                                            format!("video-cue-copy-{i}"),
                                                            "复制",
                                                            Action::VideoCopySubtitle(Some(i)),
                                                            cx,
                                                        )
                                                        .ghost()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        ),
                                                    )
                                                    .child(
                                                        this.button(
                                                            format!("video-cue-annotate-{i}"),
                                                            ui.text("+ 批注", "+ Nota"),
                                                            Action::VideoAnnotate(i),
                                                            cx,
                                                        )
                                                        .ghost()
                                                        .disabled(
                                                            this.video.annotation_instance.is_empty()
                                                                || cue_front.trim().is_empty(),
                                                        )
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        ),
                                                    )
                                                    .child(if saved.is_empty() {
                                                        this.button(
                                                            format!("video-cue-save-{i}"),
                                                            ui.text("收藏本句", "Guardar frase"),
                                                            Action::VideoSaveCue(i),
                                                            cx,
                                                        )
                                                        .ghost()
                                                        .disabled(
                                                            this.tasks.foreground.is_running()
                                                                || cue_front.trim().is_empty(),
                                                        )
                                                        .tooltip("用本句时间范围导出片段并加入闪卡")
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        )
                                                    } else {
                                                        this.button(
                                                            format!("video-cue-saved-{i}"),
                                                            ui.text("已收藏", "Guardado"),
                                                            Action::SavedClips(saved),
                                                            cx,
                                                        )
                                                        .ghost()
                                                        .selected(true)
                                                        .tooltip(ui.text("已加入闪卡 · 点击管理收藏复习", "Guardado como tarjeta · Gestionar para repasar"))
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        )
                                                    })
                                                    .child(
                                                        this.button(
                                                            format!(
                                                                "video-cue-repeat-infinite-{i}"
                                                            ),
                                                            "单句循环",
                                                            Action::VideoSentenceRepeat(
                                                                Some(i),
                                                                None,
                                                            ),
                                                            cx,
                                                        )
                                                        .ghost()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        ),
                                                    )
                                                    .child(
                                                        this.button(
                                                            format!("video-cue-repeat-three-{i}"),
                                                            "每句三遍",
                                                            Action::VideoSentenceRepeat(
                                                                Some(i),
                                                                Some(3),
                                                            ),
                                                            cx,
                                                        )
                                                        .ghost()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        ),
                                                    )
                                                    .child(
                                                        this.button(
                                                            format!("video-cue-repeat-five-{i}"),
                                                            "每句五遍",
                                                            Action::VideoSentenceRepeat(
                                                                Some(i),
                                                                Some(5),
                                                            ),
                                                            cx,
                                                        )
                                                        .ghost()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        ),
                                                    )
                                                    .child(
                                                        this.button(
                                                            format!("video-cue-ask-{i}"),
                                                            "问 AI",
                                                            Action::VideoAsk(video_qa::Scope::Cue(
                                                                i,
                                                            )),
                                                            cx,
                                                        )
                                                        .ghost()
                                                        .disabled(this.chat.running)
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        ),
                                                    ),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if this.subtitle_dragged(){cx.stop_propagation();return;}
                                        this.handle(Action::VideoPlayCue(i), window, cx)
                                    }))
                                    .into_any_element()
                            }),
                        )
                        .flex_1()
                        .min_h_0()
                        .w_full();
                study = study.child(self.video_subtitle_toolbar(cx));
                if let Some(editor) = self.video_annotation_editor(cx) {
                    study = study.child(editor);
                }
                if self.video.transcript_open {
                    study = study.child(self.video_transcript_view(window, cx));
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
                    study = study.child(transcript);
                }
            }
            1 => {
                if let Some(series) = &self.video.series {
                    let current = series.current;
                    let parts = uniform_list(
                                "bilibili-parts",
                                count,
                                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                    range
                                        .filter_map(|i| {
                                            let series = this.video.series.as_ref()?;
                                            let part = series.parts.get(i)?;
                                            let playing = this.media.session.is_video()
                                                && series.current == Some(i)
                                                && part.path.as_ref()
                                                    == this.media.session.path.as_ref();
                                            Some(
                                                div()
                                                    .id(("bili-part", i))
                                                    .h(px(PART_ROW_HEIGHT))
                                                    .w_full()
                                                    .px_3()
                                                    .py_2()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .cursor_pointer()
                                                    .bg(if playing {
                                                        cx.theme().accent
                                                    } else {
                                                        cx.theme().background
                                                    })
                                                    .child(
                                                        div()
                                                            .w(px(32.))
                                                            .flex_shrink_0()
                                                            .text_sm()
                                                            .text_color(cx.theme().primary)
                                                            .child(format!("P{}", part.number)),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .flex()
                                                            .flex_col()
                                                            .gap_1()
                                                            .child(
                                                                div()
                                                                    .text_sm()
                                                                    .truncate()
                                                                    .child(part.title.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(
                                                                        cx.theme().muted_foreground,
                                                                    )
                                                                    .child(format!(
                                                                        "{} · {}",
                                                                        clock(part.duration),
                                                                        if playing {
                                                                            ui.text("正在播放", "Reproduciendo")
                                                                        } else if series
                                                                            .cached(i)
                                                                            .is_some()
                                                                        {
                                                                            ui.text("已下载", "Descargado")
                                                                        } else {
                                                                            ui.text("点击下载并播放", "Haz clic para descargar y reproducir")
                                                                        }
                                                                    )),
                                                            ),
                                                    )
                                                    .child({
                                                        let star_key =
                                                            clarora_gpui::video_stars::part_key(
                                                                series, i,
                                                            )
                                                            .unwrap_or_default();
                                                        let starred =
                                                            clarora_gpui::video_stars::is_starred_in(
                                                                &this.video.starred_keys,
                                                                &star_key,
                                                            );
                                                        div()
                                                            .id(("bili-part-star", i))
                                                            .flex_shrink_0()
                                                            .px_2()
                                                            .text_lg()
                                                            .cursor_pointer()
                                                            .text_color(if starred {
                                                                cx.theme().primary
                                                            } else {
                                                                cx.theme().muted_foreground
                                                            })
                                                            .child(if starred {
                                                                "★"
                                                            } else {
                                                                "☆"
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    cx.stop_propagation();
                                                                    this.handle(
                                                                        Action::VideoStar(
                                                                            star_key.clone(),
                                                                        ),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            if !this.tasks.foreground.is_running() {
                                                                this.handle(
                                                                    Action::SelectPart(i),
                                                                    window,
                                                                    cx,
                                                                );
                                                            }
                                                        },
                                                    ))
                                                    .into_any_element(),
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                }),
                            )
                            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::FitList)
                            .track_scroll(&self.video.parts_scroll)
                            .size_full()
                            .pr_3();
                    study = study
                                .child(div().px_3().py_2().flex().flex_col().gap_1()
                                    .child(self.button("parts-translate-all", {
                                        let name = ui.translation_name(self.settings.target_lang);
                                        match ui {
                                            UiLang::Zh => format!("全部P翻译{name}"),
                                            UiLang::Es => format!("Traducir todas las partes al {name}"),
                                        }
                                    },Action::VideoTranslateAll,cx).outline().disabled(self.tasks.foreground.is_running()||self.tasks.video_job.is_some()||self.video.series.is_none()))
                                    .child(self.button("parts-transcribe-all", ui.text("全部P生成字幕", "Generar subtítulos para todas las partes"),Action::VideoTranscribeAll,cx).primary().disabled(self.tasks.foreground.is_running()||self.tasks.video_job.is_some()||!self.media.session.is_video()||self.media.session.path.is_none()))
                                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(ui.text("已有字幕跳过 · 未下载的P先下载 · 可切换播放，退出应用会停止任务", "Omite las partes con subtítulos y descarga las que faltan. Puedes cambiar de vídeo. La tarea se detiene al salir."))))
                                .child(
                                    div()
                                        .px_3()
                                        .py_2()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .flex_wrap()
                                        .child(
                                            self.button(
                                                "previous-part",
                                                ui.text("上一P", "Parte anterior"),
                                                Action::SelectPart(
                                                    current.unwrap_or(0).saturating_sub(1),
                                                ),
                                                cx,
                                            )
                                            .disabled(
                                                self.tasks.foreground.is_running()
                                                    || current.is_none_or(|i| i == 0),
                                            ),
                                        )
                                        .child(
                                            self.button(
                                                "next-part",
                                                ui.text("下一P", "Parte siguiente"),
                                                Action::SelectPart(current.unwrap_or(0) + 1),
                                                cx,
                                            )
                                            .disabled(
                                                self.tasks.foreground.is_running()
                                                    || current.is_none_or(|i| i + 1 >= count),
                                            ),
                                        )
                                        .child(
                                            self.button(
                                                "auto-next-part",
                                                if self.video.auto_next_part {
                                                    ui.text("自动连播 ✓", "Reproducción automática ✓")
                                                } else {
                                                    ui.text("自动连播", "Reproducción automática")
                                                },
                                                Action::AutoNextPart,
                                                cx,
                                            )
                                            .ghost(),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("bilibili-parts-viewport")
                                        .relative()
                                        .flex_1()
                                        .min_h_0()
                                        .overflow_hidden()
                                        .on_scroll(|_, _, cx| cx.stop_propagation())
                                        .child(parts)
                                        .child(
                                            Scrollbar::vertical(&self.video.parts_scroll)
                                                .mode(ScrollbarMode::Always),
                                        ),
                                );
                } else {
                    study = study.child(
                                div()
                                    .p_5()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(
                                        ui.text("在「导入视频」中粘贴 B 站、YouTube、抖音、TikTok、微博或 X 链接；B 站读取选集后可在这里切换。", "Pega un enlace de Bilibili, YouTube, Douyin, TikTok, Weibo o X en «Importar vídeo». Después puedes elegir episodios de Bilibili aquí."),
                                    ),
                            );
                }
            }
            _ => {}
        }
        study
    }
}
