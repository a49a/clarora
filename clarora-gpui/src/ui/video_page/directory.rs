use super::*;
impl AppView {
    fn directory_parts(&self, cx: &mut Context<Self>) -> Div {
        let ui = self.ui_lang;
        let count = self.video.series.as_ref().map_or(0, |s| s.parts.len());
        let mut study = div().flex().flex_col().min_h_0().flex_1();
        if count > 0 {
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
            if self.video.directory_batch {
                let name = ui.translation_name(self.settings.target_lang);
                let label = match ui {
                    UiLang::Zh => format!("全部分集翻译{name}"),
                    UiLang::Es => format!("Traducir todas las partes al {name}"),
                };
                let busy = self.tasks.foreground.is_running() || self.tasks.video_job.is_some();
                study=study.child(div().p_2().flex().flex_col().gap_1()
.child(self.button("parts-translate-all",label,Action::VideoTranslateAll,cx).outline().disabled(busy))
.child(self.button("parts-transcribe-all",ui.text("全部分集生成字幕","Generar subtítulos"),Action::VideoTranscribeAll,cx).primary().disabled(busy||!self.media.session.is_video()||self.media.session.path.is_none()))
.child(div().text_xs().text_color(cx.theme().muted_foreground).child(ui.text("跳过已有字幕，自动下载缺失分集。退出应用后任务停止。","Se omiten subtítulos existentes y se descargan partes pendientes. Al salir se detiene la tarea."))));
            }
            study = study.child(
                div()
                    .id("bilibili-parts-viewport")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .child(parts)
                    .child(
                        Scrollbar::vertical(&self.video.parts_scroll).mode(ScrollbarMode::Always),
                    ),
            );
        }
        study
    }
}
impl AppView {
    pub(crate) fn directory_visible(&self) -> bool {
        !self.video_preview_active()
            && (matches!(self.video.tab, 1 | 3) || self.video.directory_open)
    }
    pub(super) fn video_content_width(&self, w: &Window) -> f32 {
        let width = self.video_available_width(w);
        if width >= 760. && self.video_preview_active() && !self.preview_episodes().is_empty() {
            width - 300.
        } else if width >= 860. && self.directory_visible() {
            width - 350.
        } else {
            width
        }
    }
    pub(super) fn resource_toggle(&self, cx: &Context<Self>) -> Button {
        let ui = self.ui_lang;
        let open = self.directory_visible();
        let (label, icon, tip) = if open {
            (
                ui.text("收起", "Ocultar"),
                "video-panel-close",
                ui.text("收起右侧栏", "Ocultar el panel derecho"),
            )
        } else {
            (
                ui.text("选集", "Episodios"),
                "video-panel-open",
                ui.text("展开选集", "Ver episodios"),
            )
        };
        let button = self
            .button("video-resource-toggle", label, Action::VideoPanel(1), cx)
            .icon(Icon::new(IconName::ChevronDown).path(format!("ui/{icon}.svg")))
            .tooltip(tip)
            .h(px(30.))
            .flex_shrink_0();
        if open {
            button.ghost()
        } else {
            button.outline()
        }
    }

    pub(super) fn directory_controls(&self, row: Div, cx: &Context<Self>) -> Div {
        let ui = self.ui_lang;
        let parts = self.video.series.as_ref().filter(|s| s.parts.len() > 1);
        let (j, n, prev, next) = if let Some(series) = parts {
            let Some(j) = series.current.filter(|&j| j < series.parts.len()) else {
                return row;
            };
            (
                j,
                series.parts.len(),
                Action::SelectPart(j.saturating_sub(1)),
                Action::SelectPart(j + 1),
            )
        } else {
            let items = self.video_queue().collect::<Vec<_>>();
            let Some(j) = items
                .iter()
                .position(|v| Some(&v.id) == self.video.collection.selected.as_ref())
            else {
                return row;
            };
            if items.len() < 2 {
                return row;
            }
            (
                j,
                items.len(),
                Action::VideoSelect(items[j.saturating_sub(1)].id.clone()),
                Action::VideoSelect(items[(j + 1).min(items.len() - 1)].id.clone()),
            )
        };
        let busy = self.tasks.foreground.is_running();
        let prefix = if parts.is_some() { "P" } else { "" };
        row.child(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_1()
                .child(
                    self.button("player-prev-part", "‹", prev, cx)
                        .ghost()
                        .disabled(busy || j == 0)
                        .tooltip(ui.text("上一个", "Anterior")),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("{prefix}{:02} / {n}", j + 1)),
                )
                .child(
                    self.button("player-next-part", "›", next, cx)
                        .ghost()
                        .disabled(busy || j + 1 >= n)
                        .tooltip(ui.text("下一个", "Siguiente")),
                ),
        )
    }
    pub(super) fn video_directory(&mut self, overlay: bool, cx: &mut Context<Self>) -> Div {
        let ui = self.ui_lang;
        let library = self.video_section() == app_state::VideoSection::Library;
        let parts = !library
            && self.video.series.is_some()
            && (self.video.tab == 1 || self.video.collection.items.is_empty());
        let mut rail = div()
            .h_full()
            .max_w_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .when(library, |v| v.w_full().max_w(px(960.)).py_4())
            .when(!library, |v| {
                v.w(px(350.))
                    .flex_shrink_0()
                    .border_l_1()
                    .border_color(cx.theme().border)
                    .when(overlay, |v| {
                        v.absolute().right_0().top_0().shadow_lg().occlude()
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .px_3()
                            .py_2()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(ui.text("选集", "Episodios")),
                            )
                            .child(self.resource_toggle(cx)),
                    )
            });
        if parts {
            rail = rail
                .child(
                    div()
                        .flex()
                        .items_center()
                        .px_2()
                        .gap_1()
                        .when(!self.video.collection.items.is_empty(), |v| {
                            v.child(Button::new("directory-back").label("‹").ghost().on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.video.tab = 0;
                                    this.video.directory_open = true;
                                    cx.notify();
                                }),
                            ))
                        })
                        .child(
                            div().flex_1().truncate().text_sm().child(
                                self.video
                                    .series
                                    .as_ref()
                                    .map(|s| s.title.clone())
                                    .unwrap_or_default(),
                            ),
                        ),
                )
                .child(self.directory_parts(cx));
        } else {
            let q = if library {
                self.inputs
                    .value(InputKey::VideoDirectorySearch, cx)
                    .trim()
                    .to_lowercase()
            } else {
                String::new()
            };
            let group = if library {
                self.video.group.as_str()
            } else {
                self.playing_video_group()
            };
            let mut indexes = self
                .video
                .collection
                .items
                .iter()
                .enumerate()
                .filter(|(_, v)| {
                    video_library::matches_group(v, group)
                        && (!library
                            || !self.video.star_only
                            || clarora_gpui::video_stars::video_starred_in(
                                &self.video.starred_keys,
                                v,
                            ))
                        && (q.is_empty() || v.title.to_lowercase().contains(&q))
                })
                .map(|(i, _)| i)
                .collect::<Vec<_>>();
            if library {
                indexes.sort_by_cached_key(|&i| {
                    std::cmp::Reverse(
                        self.video_progress
                            .last_studied(&self.video.collection.items[i]),
                    )
                });
            }
            let anchor = (
                self.video.collection.selected.clone(),
                group.to_owned(),
                library && self.video.star_only,
                q,
            );
            if self.video.directory_anchor.as_ref() != Some(&anchor) {
                if !indexes.is_empty() {
                    let current = indexes
                        .iter()
                        .position(|i| {
                            Some(&self.video.collection.items[*i].id)
                                == self.video.collection.selected.as_ref()
                        })
                        .unwrap_or(0);
                    self.video
                        .directory_scroll
                        .scroll_to_item(current, gpui::ScrollStrategy::Center);
                }
                self.video.directory_progress.borrow_mut().clear();
                self.video.directory_anchor = Some(anchor);
            }
            let n = indexes.len();
            if library {
                rail = rail.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .pb_4()
                        .child(self.video_group_header_menu(cx))
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("{n} {}", ui.text("个视频", "vídeos"))),
                        )
                        .child(div().flex_1())
                        .child(
                            div()
                                .w(px(230.))
                                .max_w_full()
                                .child(Input::new(&self.inputs[InputKey::VideoDirectorySearch])),
                        )
                        .child(
                            self.button(
                                "directory-stars",
                                if self.video.star_only { "★" } else { "☆" },
                                Action::VideoStarFilter,
                                cx,
                            )
                            .selected(self.video.star_only)
                            .tooltip(ui.text("只看星标", "Solo destacadas")),
                        )
                        .child(
                            self.button(
                                "video-import",
                                ui.text("＋ 导入视频", "Importar vídeo"),
                                Action::VideoImport,
                                cx,
                            )
                            .h(px(34.))
                            .primary()
                            .disabled(self.tasks.foreground.is_running()),
                        ),
                );
            }
            rail = if n == 0 {
                rail.child(
                    div()
                        .flex_1()
                        .p_4()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(if self.video.collection.items.is_empty() {
                            ui.text(
                                "导入本地视频，或到「发现」试看。",
                                "Importa un vídeo o explora el catálogo.",
                            )
                        } else {
                            ui.text("没有匹配的视频", "Sin resultados")
                        }),
                )
            } else {
                let list = uniform_list(
                    "directory-list",
                    n,
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|j| {
                                let video = this.video.collection.items.get(*indexes.get(j)?)?;
                                Some(this.directory_row(video, j, cx))
                            })
                            .collect()
                    }),
                )
                .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::FitList)
                .track_scroll(&self.video.directory_scroll)
                .size_full();
                rail.child(div().flex_1().min_h_0().px_2().child(list))
            };
        }
        if library {
            return rail;
        }
        rail.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .border_t_1()
                .border_color(cx.theme().border)
                .p_2()
                .child(
                    self.button(
                        "directory-auto",
                        ui.text("自动连播", "Reproducción automática"),
                        Action::AutoNextPart,
                        cx,
                    )
                    .selected(self.video.auto_next_part),
                )
                .when(parts, |v| {
                    v.child(
                        Button::new("directory-batch")
                            .small()
                            .ghost()
                            .label(ui.text("批量处理", "En lote"))
                            .selected(self.video.directory_batch)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.video.directory_batch = !this.video.directory_batch;
                                cx.notify()
                            })),
                    )
                }),
        )
    }
    pub(super) fn directory_row(
        &self,
        v: &video_library::Video,
        j: usize,
        cx: &Context<Self>,
    ) -> Div {
        let ui = self.ui_lang;
        let current = !self.video_preview_active()
            && Some(&v.id) == self.video.collection.selected.as_ref()
            && self.media.session.is_video();
        let busy = self.tasks.foreground.is_running();

        let status = if current && self.video_section() == app_state::VideoSection::Library {
            format!(
                "{} {} / {}",
                ui.text("继续学习", "Continuar"),
                clock(self.media.snapshot.position),
                clock(self.media.snapshot.duration)
            )
        } else if current {
            format!(
                "{} · {}",
                ui.text("当前播放", "Actual"),
                clock(self.media.snapshot.duration)
            )
        } else if !self.video.is_playable_cached(v) {
            if v.can_download() {
                ui.text("下载并播放", "Descargar").into()
            } else {
                ui.text("文件不可用", "No disponible").into()
            }
        } else if let Some((completed, position)) = *self
            .video
            .directory_progress
            .borrow_mut()
            .entry(v.id.clone())
            .or_insert_with(|| {
                self.directory_progress(v)
                    .map(|it| (it.completed, it.position))
            })
        {
            if completed {
                ui.text("已学完", "Completado").into()
            } else {
                format!("{} {}", ui.text("上次学到", "Continuar"), clock(position))
            }
        } else {
            ui.text("未学习", "Sin empezar").into()
        };
        let key = clarora_gpui::video_stars::video_key(v);
        let star = clarora_gpui::video_stars::is_starred_in(&self.video.starred_keys, &key);
        div().h(px(65.)).py_1().child(
            div()
                .flex()
                .items_center()
                .size_full()
                .rounded_lg()
                .border_l_2()
                .border_color(if current {
                    cx.theme().primary
                } else {
                    gpui::transparent_black()
                })
                .when(current, |r| r.bg(cx.theme().accent))
                .child(
                    div()
                        .id(("directory-play", j))
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .h_full()
                        .rounded_md()
                        .hover(|r| r.bg(cx.theme().accent))
                        .when(
                            !busy && (self.video.is_playable_cached(v) || v.can_download()),
                            |r| {
                                let id = v.id.clone();
                                r.cursor_pointer().on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.handle(Action::VideoSelect(id.clone()), window, cx);
                                        if this.video_available_width(window) < 860.
                                            && this.video.tab == 0
                                        {
                                            this.video.directory_open = false;
                                        }
                                        cx.notify();
                                    },
                                ))
                            },
                        )
                        .child(
                            div()
                                .w(px(35.))
                                .text_center()
                                .text_xs()
                                .text_color(if current {
                                    cx.theme().primary
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .child(format!("{:02}", j + 1)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(v.title.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(if current {
                                            cx.theme().primary
                                        } else {
                                            cx.theme().muted_foreground
                                        })
                                        .child(status),
                                ),
                        ),
                )
                .child(if let Some(s) = &v.series {
                    self.button(
                        format!("directory-parts-{j}"),
                        format!("{} {} ›", s.parts.len(), ui.text("集", "ep.")),
                        Action::VideoEpisodes(v.id.clone()),
                        cx,
                    )
                    .ghost()
                    .disabled(busy)
                    .tooltip(ui.text("展开分集", "Ver episodios"))
                } else {
                    self.button(
                        format!("directory-star-{j}"),
                        if star { "★" } else { "☆" },
                        Action::VideoStar(key),
                        cx,
                    )
                    .ghost()
                    .selected(star)
                })
                .child(self.video_row_menu(v, cx)),
        )
    }
}
