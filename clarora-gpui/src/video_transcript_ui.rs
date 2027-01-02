//! Video subtitle controls and the in-place English reading view.
use super::*;
use crate::app_state::TranscriptSelection;

fn transcript_selected_bytes(
    selection: Option<TranscriptSelection>,
    index: usize,
    len: usize,
) -> Option<std::ops::Range<usize>> {
    let selection = selection?;
    let (start_paragraph, start_byte, end_paragraph, end_byte) =
        if selection.anchor <= selection.focus {
            (
                selection.anchor.0,
                selection.anchor.1,
                selection.focus.0,
                selection.focus.1,
            )
        } else {
            (
                selection.focus.0,
                selection.focus.1,
                selection.anchor.0,
                selection.anchor.1,
            )
        };
    if index < start_paragraph || index > end_paragraph {
        return None;
    }
    if start_paragraph == end_paragraph {
        return (start_byte < end_byte).then_some(start_byte..end_byte);
    }
    if index == start_paragraph {
        return (start_byte < len).then_some(start_byte..len);
    }
    if index == end_paragraph {
        return (end_byte > 0).then_some(0..end_byte);
    }
    Some(0..len)
}

fn transcript_runs(
    text: &str,
    selection: Option<TranscriptSelection>,
    index: usize,
    window: &Window,
    selection_color: Hsla,
    skill_ranges: &[std::ops::Range<usize>],
    skill_color: Hsla,
) -> Vec<TextRun> {
    let style = window.text_style();
    let font = style.font();
    let selection = transcript_selected_bytes(selection, index, text.len()).filter(|range| {
        range.start <= range.end
            && range.end <= text.len()
            && text.is_char_boundary(range.start)
            && text.is_char_boundary(range.end)
    });
    let skill_ranges = skill_ranges
        .iter()
        .filter_map(|range| {
            let start = range.start.min(text.len());
            let end = range.end.min(text.len());
            (start < end && text.is_char_boundary(start) && text.is_char_boundary(end))
                .then_some(start..end)
        })
        .collect::<Vec<_>>();
    let mut points = vec![0usize, text.len()];
    if let Some(selected) = &selection {
        points.push(selected.start);
        points.push(selected.end);
    }
    for range in &skill_ranges {
        points.push(range.start);
        points.push(range.end);
    }
    points.sort_unstable();
    points.dedup();
    let mut runs = Vec::new();
    for pair in points.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if start >= end {
            continue;
        }
        let selected = selection
            .as_ref()
            .is_some_and(|selected| selected.start <= start && end <= selected.end);
        let underlined = skill_ranges
            .iter()
            .any(|range| range.start <= start && end <= range.end);
        runs.push(TextRun {
            len: end - start,
            font: font.clone(),
            color: if underlined { skill_color } else { style.color },
            background_color: selected.then_some(selection_color),
            underline: underlined.then_some(UnderlineStyle {
                thickness: px(2.),
                color: Some(skill_color),
                wavy: false,
            }),
            strikethrough: None,
        });
    }
    runs
}

impl AppView {
    pub(super) fn video_preview_transcript(&self, cx: &mut Context<Self>) -> Div {
        let preview = &self.video.discover;
        if preview.preview_cues.is_empty() {
            return div()
                .flex_1()
                .p_4()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(if preview.preview_subtitles.is_some() {
                    "正在加载官方字幕…"
                } else if preview.preview_active.as_ref().is_some_and(|(url, _, _)| {
                    clarora_gpui::video_discover::domestic::daily_article(url)
                }) {
                    "当前视频没有独立字幕，点击「导入精听」后可生成双语字幕。"
                } else if preview
                    .preview_active
                    .as_ref()
                    .is_some_and(|(url, _, _)| clarora_gpui::video_discover::domestic::bili(url))
                {
                    "字幕可能已嵌入画面。导入精听后可生成双语字幕。"
                } else {
                    "当前试看视频无官方字幕，点击上方「下载精听」后可生成双语字幕"
                });
        }
        let full = self.video.transcript_open;
        let seq = preview.preview_seq;
        centered_list(
            &preview.preview_center,
            preview.preview_scroll.clone(),
            true,
            preview.preview_active_cue,
            cx.processor(move |this, i: usize, _, cx| {
                let d = &this.video.discover;
                let Some(cue) = d.preview_cues.get(i) else {
                    return div().into_any_element();
                };
                let start = cue.start;
                let active = d.preview_active_cue == Some(i);
                div()
                    .id(("preview-cue", i))
                    .w_full()
                    .px_4()
                    .cursor_pointer()
                    .when(full, |v| v.py_1())
                    .when(!full, |v| {
                        v.py_3().flex().gap_3().child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(clock(start)),
                        )
                    })
                    .hover(|v| v.bg(cx.theme().accent))
                    .when(active, |v| {
                        v.bg(cx.theme().primary.opacity(0.12))
                            .text_color(cx.theme().primary)
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .child(cue.text.clone()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.video_preview_active() && this.video.discover.preview_seq == seq {
                            this.handle(Action::VideoTimelineSeek(start), window, cx);
                        }
                    }))
                    .into_any_element()
            }),
        )
        .flex_1()
        .min_h_0()
        .w_full()
    }

    /// Inline note editor for one subtitle sentence. Rendered inside the video
    /// study column, so it never needs absolute positioning over the player.
    pub(super) fn video_annotation_editor(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let editor = self.video.annotation_editor.as_ref()?;
        let ui = self.ui_lang;
        let accent = design::annotation_accent(cx);
        let quote = self.value(crate::InputKey::VideoAnnotationQuote, cx);
        Some(
            panel(cx)
                .id("video-annotation-editor")
                .border_color(accent.opacity(0.5))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            div()
                                .px_1()
                                .rounded_sm()
                                .bg(accent.opacity(0.14))
                                .text_color(accent)
                                .child(clarora_gpui::annotations::clock(editor.anchor.start)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(cx.theme().foreground)
                                .child(if quote.trim().is_empty() {
                                    ui.text("新批注", "Nueva nota").to_string()
                                } else {
                                    quote.trim().to_string()
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(ui.text("目标短语 / 单词", "Frase o palabra objetivo")),
                        )
                        .child(Input::new(&self.inputs[crate::InputKey::VideoAnnotationQuote]).small())
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(ui.text(
                                    "默认填入整句；可删改成要重点记忆的词或短语，原文中会以琥珀色下划线标出。",
                                    "Se rellena con la frase completa; recorta una palabra o expresión para subrayarla en el original.",
                                )),
                        ),
                )
                .child(Input::new(&self.inputs[crate::InputKey::VideoAnnotation]).small())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(
                            self.button(
                                "video-annotation-cancel",
                                ui.text("取消", "Cancelar"),
                                Action::VideoAnnotationCancel,
                                cx,
                            )
                            .ghost()
                            .small(),
                        )
                        .child(
                            self.button(
                                "video-annotation-save",
                                ui.text("保存批注", "Guardar nota"),
                                Action::VideoAnnotationSave,
                                cx,
                            )
                            .primary()
                            .small(),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Compact annotation chips for one subtitle sentence, with inline edit and
    /// delete. Clicking the chip body keeps the row's seek behaviour.
    pub(super) fn video_cue_annotations(
        &self,
        index: usize,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let indices = self.video.annotation_cues.get(&index)?;
        let ui = self.ui_lang;
        let accent = design::annotation_accent(cx);
        let mut row = div().flex().flex_wrap().items_center().gap_1();
        for annotation_index in indices {
            let Some(annotation) = self.video.annotations.get(*annotation_index) else {
                continue;
            };
            let note = annotation.note.trim().to_string();
            row = row.child(
                div()
                    .id(SharedString::from(format!(
                        "video-cue-annotation-{}",
                        annotation.id
                    )))
                    .flex()
                    .items_center()
                    .gap_1()
                    .pl_2()
                    .pr_1()
                    .py_0p5()
                    .rounded_full()
                    .bg(accent.opacity(0.12))
                    .text_xs()
                    .text_color(accent)
                    .child(
                        div()
                            .max_w(px(170.))
                            .truncate()
                            .child(annotation.quote.clone()),
                    )
                    .when(!note.is_empty(), |chip| {
                        chip.tooltip(move |window, cx| Tooltip::new(note.clone()).build(window, cx))
                    })
                    .child(
                        self.button(
                            format!("video-annotation-edit-{}", annotation.id),
                            ui.text("编辑", "Editar"),
                            Action::VideoAnnotationEdit(annotation.id.clone()),
                            cx,
                        )
                        .ghost()
                        .xsmall()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                    )
                    .child(
                        self.button(
                            format!("video-annotation-delete-{}", annotation.id),
                            ui.text("删除", "Eliminar"),
                            Action::VideoAnnotationDelete(annotation.id.clone()),
                            cx,
                        )
                        .ghost()
                        .xsmall()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                    ),
            );
        }
        Some(row.into_any_element())
    }

    /// Render one video cue's original text with inline amber underlines for
    /// annotated phrases. Cues without a matching annotation keep the shared
    /// saved-clip renderer byte-for-byte, so existing styles and selection
    /// probes never change.
    pub(super) fn video_cue_text(
        &self,
        index: usize,
        cue: &Cue,
        font: f32,
        center: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(marks) = self
            .video
            .annotation_placements
            .get(&index)
            .filter(|marks| !marks.is_empty())
        else {
            return self.marked_cue(false, index, cue, font, center, cx);
        };
        let original = clarora_gpui::annotations::cue_original(cue);
        let word_spans = clarora_gpui::annotations::word_char_spans(&original);
        let word_byte_spans = clarora_gpui::annotations::word_byte_spans(&original);
        let masked = self.video_repeat_masks_english()
            && self
                .media
                .session
                .video_sentence()
                .is_some_and(|session| session.index == index);
        let skill_flags = if masked {
            Vec::new()
        } else {
            self.skill_word_matches(&original)
        };
        let skill_accent = design::skill_accent(cx);
        let accent = design::annotation_accent(cx);
        let mut line = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .gap_x_1()
            .gap_y_1()
            .when(center, |v| v.justify_center());
        for (j, word) in subtitles::words(cue).into_iter().enumerate() {
            let annotation = word_spans
                .get(j)
                .and_then(|span| {
                    marks
                        .iter()
                        .find(|(range, _)| span.start < range.end && span.end > range.start)
                })
                .and_then(|(_, annotation_index)| self.video.annotations.get(*annotation_index));
            let annotation_id = annotation.map(|annotation| annotation.id.clone());
            let note = annotation
                .map(|annotation| annotation.note.trim().to_string())
                .filter(|note| !note.is_empty());
            let saved = self.saved_at(false, word.start, word.end);
            let is_saved = !saved.is_empty();
            let skill_matched = skill_flags.get(j).copied().unwrap_or(false);
            let skill_word_range = skill_matched
                .then(|| word_byte_spans.get(j).cloned())
                .flatten();
            let skill_popover_active = skill_word_range.is_some();
            let skill_popover_annotation =
                annotation.map(|ann| learning_skill_ui::PopoverAnnotation {
                    quote: ann.quote.clone(),
                    note: ann.note.clone(),
                    edit_action: Action::VideoAnnotationEdit(ann.id.clone()),
                });
            let saved_tip = is_saved.then(|| "已加入闪卡 · 右键管理收藏复习".to_string());
            let tip = match (note, saved_tip) {
                (Some(note), Some(saved)) => Some(format!("{note}\n{saved}")),
                (Some(note), None) => Some(note),
                (None, Some(saved)) => Some(saved),
                (None, None) => None,
            };
            let cell = div()
                .id(("video-saved-word", index * 100000 + j))
                .relative()
                .text_size(px(font))
                .border_b_2()
                .border_color(gpui::transparent_black())
                .child(self.subtitle_fragment(subtitle_text_ui::Surface::Video, index, Some(j), cx))
                .when_some(tip, |cell, tip| {
                    cell.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                })
                .when(annotation_id.is_some(), |cell| {
                    cell.border_color(accent)
                        .cursor_pointer()
                        .when(!skill_popover_active, |cell| {
                            cell.on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                if this.subtitle_dragged() {
                                    return;
                                }
                                if let Some(id) = annotation_id.clone() {
                                    this.handle(Action::VideoAnnotationEdit(id), window, cx);
                                }
                            }))
                        })
                })
                .when(is_saved, |cell| {
                    cell.underline()
                        .cursor_pointer()
                        .text_color(cx.theme().primary)
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.handle(Action::SavedClips(saved.clone()), window, cx);
                            }),
                        )
                })
                .when(skill_matched, |cell| {
                    cell.underline()
                        .text_decoration_2()
                        .text_decoration_color(skill_accent)
                        .when(!is_saved, |word| word.text_color(skill_accent))
                        .cursor_pointer()
                        .hover(move |style| style.bg(skill_accent.opacity(0.18)).rounded_sm())
                });
            if let Some(word_range) = skill_word_range {
                line = line.child(self.learning_skill_word_popover_with_annotation(
                    format!("video-ann-skill-word-{index}-{j}"),
                    &original,
                    word_range,
                    skill_popover_annotation,
                    cell,
                    true,
                    cx,
                ));
            } else {
                line = line.child(cell);
            }
        }
        line.into_any_element()
    }

    pub(super) fn video_subtitle_toolbar(&self, cx: &Context<Self>) -> AnyElement {
        self.video_toolbar_layout(false, cx)
    }

    pub(super) fn video_toolbar_layout(&self, inline: bool, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let busy = self.tasks.foreground.is_running() || self.tasks.video_job.is_some();
        let no_media = !self.media.session.is_video() || self.media.session.path.is_none();
        let no_cues = self.video.cues.is_empty();
        let target = self.settings.target_lang;
        let has_translation = self.video.has_translation(target);
        let no_english = self.video.transcript.text.is_empty();
        let scope = self
            .video
            .series
            .as_ref()
            .and_then(|series| {
                series.current.filter(|index| {
                    series
                        .parts
                        .get(*index)
                        .is_some_and(|part| part.path.is_some() && part.path == self.video.path)
                })
            })
            .map(|index| match ui {
                UiLang::Zh => format!("当前 P{}", index + 1),
                UiLang::Es => format!("Parte actual P{}", index + 1),
            })
            .unwrap_or_else(|| ui.text("本视频", "Vídeo actual").into());
        let collection = self
            .video
            .series
            .as_ref()
            .map(|series| match ui {
                UiLang::Zh => format!("整个合集 · {} P", series.parts.len()),
                UiLang::Es => format!("Colección completa · {} partes", series.parts.len()),
            })
            .unwrap_or_else(|| ui.text("整个合集", "Colección completa").into());
        let stronger = self.stronger_local_model();
        let mut more = self
            .subtitle_import_options(true)
            .into_iter()
            .map(|(label, action)| (label, action, false, no_media || busy))
            .collect::<Vec<_>>();
        more.extend([
            (
                ui.text("复制选中文字", "Copiar texto seleccionado").into(),
                Action::CopySelectedSubtitle,
                false,
                !self.has_subtitle_selection(),
            ),
            (
                ui.text(
                    "当前视频 · 复制双语字幕",
                    "Copiar subtítulos bilingües del vídeo",
                )
                .into(),
                Action::VideoCopySubtitle(None),
                false,
                no_cues,
            ),
            (
                ui.text("当前视频 · 导出 SRT", "Exportar SRT del vídeo")
                    .into(),
                Action::VideoSubtitleExport,
                false,
                no_cues,
            ),
            (
                match ui {
                    UiLang::Zh => format!("{collection} · 生成英文字幕"),
                    UiLang::Es => format!("{collection} · Generar subtítulos en inglés"),
                },
                Action::VideoTranscribeAll,
                false,
                self.video.series.is_none() || busy || no_media,
            ),
            (
                match ui {
                    UiLang::Zh => format!("{collection} · 翻译{}字幕", ui.translation_name(target)),
                    UiLang::Es => {
                        format!("{collection} · Traducir al {}", ui.translation_name(target))
                    }
                },
                Action::VideoTranslateAll,
                false,
                self.video.series.is_none() || busy,
            ),
        ]);
        use crate::app_state::VideoTextMode::*;
        let display = self.video.text_mode;
        let hidden = display == Blind || self.video_repeat_masks_english();
        more.splice(
            0..0,
            [
                (
                    if no_cues {
                        ui.text("生成字幕", "Generar subtítulos")
                    } else {
                        ui.text("重新生成字幕", "Regenerar subtítulos")
                    }
                    .into(),
                    Action::VideoTranscribe,
                    false,
                    busy || no_media,
                ),
                (
                    if has_translation {
                        ui.text("重新翻译字幕", "Volver a traducir").to_string()
                    } else {
                        match ui {
                            UiLang::Zh => format!("翻译{}", ui.translation_name(target)),
                            UiLang::Es => format!("Traducir al {}", ui.translation_name(target)),
                        }
                    },
                    Action::VideoTranslate,
                    false,
                    no_english || busy || no_media,
                ),
                (
                    ui.text("更高精度重转写", "Transcribir con mayor precisión")
                        .into(),
                    Action::VideoTranscribeStronger,
                    false,
                    stronger.is_none() || busy || no_media,
                ),
            ],
        );
        more.splice(
            0..0,
            [
                (
                    ui.text("上下布局", "Vídeo arriba").into(),
                    Action::VideoSideBySide(false),
                    !self.video.side_by_side,
                    false,
                ),
                (
                    ui.text("左右布局", "Vídeo al lado").into(),
                    Action::VideoSideBySide(true),
                    self.video.side_by_side,
                    false,
                ),
            ],
        );
        let languages = [
            (Bilingual, ui.text("双语", "Bilingüe")),
            (Original, ui.text("原文", "Original")),
            (Blind, ui.text("盲听", "Sin texto")),
        ];
        let label = match display {
            Bilingual => languages[0].1,
            Original => languages[1].1,
            Blind => languages[2].1,
        };
        let language_menu = self.surface_menu(
            "video-language",
            format!("{label} ▾"),
            languages
                .into_iter()
                .map(|(m, label)| (label.into(), Action::VideoText(m), display == m, false))
                .collect(),
            cx,
        );
        let controls = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_1()
            .child(language_menu)
            .child(div().flex_1())
            .when(no_cues && !no_media, |v| {
                v.child(
                    self.button(
                        "video-transcribe",
                        ui.text("生成字幕", "Generar"),
                        Action::VideoTranscribe,
                        cx,
                    )
                    .primary()
                    .disabled(busy),
                )
            })
            .when(!no_cues && !self.video.transcript_open, |v| {
                v.child(
                    self.button(
                        "video-follow",
                        if self.video.follow {
                            ui.text("跟随播放", "Seguir")
                        } else {
                            ui.text("回到当前句", "Volver a la frase")
                        },
                        Action::VideoFollow,
                        cx,
                    )
                    .ghost()
                    .selected(self.video.follow)
                    .h(px(28.)),
                )
            })
            .child(self.surface_menu("video-subtitle-more", "···".into(), more, cx));
        div().id("video-subtitle-toolbar").flex_shrink_0().when(!inline,|v|v.px_3().py_3().flex_col()).flex().when(inline,|v|v.items_center()).gap_2().child(controls)
            .when(self.video.transcript_open && !hidden,|v| v
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        self.button(
                            "video-transcript-copy",
                            if self.video.transcript_selection.is_some() {
                                ui.text("复制选中", "Copiar selección")
                            } else {
                                ui.text("复制英文全文", "Copiar transcripción en inglés")
                            },
                            Action::VideoCopyTranscript,
                            cx,
                        )
                        .outline()
                        .icon(Icon::default().path("ui/copy.svg").size(px(14.)))
                        .when(!inline,|b|b.flex_1().min_w_0())
                        .h(px(32.))
                        .px_2()
                        .disabled(no_english)
                        .tooltip(ui.text("复制当前视频的全部英文字幕，不含中文与时间戳", "Copia los subtítulos en inglés sin marcas de tiempo")),
                    )
                    .child(
                        self.button(
                            "video-transcript-ask",
                            if self.video.transcript_selection.is_some() {
                                ui.text("向选中提问", "Preguntar sobre la selección")
                            } else {
                                ui.text("向全文提问", "Preguntar sobre la transcripción")
                            },
                            Action::VideoAskTranscript,
                            cx,
                        )
                        .primary()
                        .icon(Icon::default().path("ui/discover.svg").size(px(14.)))
                        .when(!inline,|b|b.flex_1().min_w_0())
                        .h(px(32.))
                        .px_2()
                        .disabled(no_english)
                        .tooltip(ui.text("将当前英文全文放入学习助手，检查引用后再发送问题", "Adjunta la transcripción al asistente para revisarla antes de preguntar")),
                    ),
            )
            .when(!inline,|v|v.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(if no_english {
                        match ui { UiLang::Zh => format!("{scope} · 生成或导入英文字幕后可复制与提问"), UiLang::Es => format!("{scope} · Genera o importa subtítulos en inglés para copiar o preguntar") }
                    } else {
                        match ui { UiLang::Zh => format!("{scope} · 英文 {} 句 · 约 {} 词",
                            self.video.transcript.cue_count, self.video.transcript.word_count
                        ), UiLang::Es => format!("{scope} · {} frases en inglés · unas {} palabras",
                            self.video.transcript.cue_count, self.video.transcript.word_count
                        ) }
                    }),
            ))
            )
            .into_any_element()
    }

    fn transcript_selection_bounds(&self) -> Option<((usize, usize), (usize, usize))> {
        let selection = self.video.transcript_selection?;
        Some(if selection.anchor <= selection.focus {
            (selection.anchor, selection.focus)
        } else {
            (selection.focus, selection.anchor)
        })
    }

    pub(super) fn transcript_selection_sentence(&self) -> Option<String> {
        let ((start_paragraph, start_byte), (end_paragraph, end_byte)) =
            self.transcript_selection_bounds()?;
        let paragraphs = &self.video.transcript.paragraphs;
        if start_paragraph >= paragraphs.len()
            || end_paragraph >= paragraphs.len()
            || start_paragraph > end_paragraph
        {
            return None;
        }
        if start_paragraph == end_paragraph {
            paragraphs.get(start_paragraph)?;
            paragraphs[start_paragraph].get(start_byte..end_byte)?;
            return clarora_gpui::assistant::extract_enclosing_sentence(
                &paragraphs[start_paragraph],
                start_byte..end_byte,
            );
        }
        if end_paragraph - start_paragraph > 2 {
            return None;
        }
        paragraphs[start_paragraph].get(start_byte..)?;
        paragraphs[end_paragraph].get(..end_byte)?;
        let mut joined = String::new();
        let mut selection_start = None;
        let mut selection_end = 0;
        for (index, paragraph) in paragraphs
            .iter()
            .enumerate()
            .take(end_paragraph + 1)
            .skip(start_paragraph)
        {
            if !joined.is_empty() {
                joined.push_str("\n\n");
            }
            let base = joined.len();
            joined.push_str(paragraph);
            if index == start_paragraph {
                selection_start = Some(base + start_byte);
            }
            if index == end_paragraph {
                selection_end = base + end_byte;
            }
        }
        let selection_start = selection_start?;
        if selection_start > selection_end {
            return None;
        }
        clarora_gpui::assistant::extract_enclosing_sentence(&joined, selection_start..selection_end)
    }

    pub(super) fn transcript_selection_text(&self) -> Option<String> {
        let ((start_paragraph, start_byte), (end_paragraph, end_byte)) =
            self.transcript_selection_bounds()?;
        let paragraphs = &self.video.transcript.paragraphs;
        if start_paragraph >= paragraphs.len() || end_paragraph >= paragraphs.len() {
            return None;
        }
        if start_paragraph == end_paragraph {
            return paragraphs[start_paragraph]
                .get(start_byte..end_byte)
                .filter(|text| !text.trim().is_empty())
                .map(str::to_owned);
        }
        let mut parts = Vec::new();
        if let Some(text) = paragraphs[start_paragraph].get(start_byte..)
            && !text.trim().is_empty()
        {
            parts.push(text);
        }
        for paragraph in &paragraphs[start_paragraph + 1..end_paragraph] {
            if !paragraph.trim().is_empty() {
                parts.push(paragraph.as_str());
            }
        }
        if let Some(text) = paragraphs[end_paragraph].get(..end_byte)
            && !text.trim().is_empty()
        {
            parts.push(text);
        }
        let text = parts.join("\n\n");
        (!text.trim().is_empty()).then_some(text)
    }

    fn transcript_paragraph_at(&self, y: Pixels) -> Option<usize> {
        let top = self.video.transcript_scroll.logical_scroll_top().item_ix;
        let mut nearest: Option<(f32, usize)> = None;
        for index in top..self.video.transcript.paragraphs.len() {
            let Some(bounds) = self.video.transcript_scroll.bounds_for_item(index) else {
                continue;
            };
            if y >= bounds.top() && y <= bounds.bottom() {
                return Some(index);
            }
            let dy = f32::from((bounds.top() - y).max(px(0.)).max(y - bounds.bottom()));
            if nearest.is_none_or(|(best, _)| dy < best) {
                nearest = Some((dy, index));
            }
            if bounds.top() > y {
                break;
            }
        }
        nearest.map(|(_, index)| index)
    }

    fn transcript_position_at(
        &self,
        position: Point<Pixels>,
        window: &Window,
    ) -> Option<(usize, usize)> {
        let paragraph = self.transcript_paragraph_at(position.y)?;
        let bounds = self.video.transcript_scroll.bounds_for_item(paragraph)?;
        let text = self.video.transcript.paragraphs.get(paragraph)?;
        let style = window.text_style();
        let run = TextRun {
            len: text.len(),
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let lines = window
            .text_system()
            .shape_text(
                SharedString::from(text.clone()),
                px(16.),
                &[run],
                Some(bounds.size.width),
                None,
            )
            .ok()?;
        let line = lines.first()?;
        let local = point(position.x - bounds.left(), position.y - bounds.top());
        if local.y >= line.size(px(24.)).height {
            return Some((paragraph, text.len()));
        }
        let byte = match line.index_for_position(local, px(24.)) {
            Ok(byte) | Err(byte) => byte,
        }
        .min(text.len());
        Some((paragraph, byte))
    }

    fn lookup_transcript_word(
        &mut self,
        index: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((paragraph, byte)) = self.transcript_position_at(position, window) else {
            return;
        };
        if paragraph != index {
            return;
        }
        let text = &self.video.transcript.paragraphs[paragraph];
        let doc = clarora_gpui::subtitle_selection::Document::from_plain(String::new(), text);
        if let Some(range) = doc.word_at(0..text.len(), byte) {
            cx.stop_propagation();
            if let Err(error) =
                self.dictionary_lookup(doc.text[range].to_string(), Some(position), window, cx)
            {
                self.report_status(FeedbackKind::Error, error.to_string());
            }
        }
    }

    pub(super) fn video_transcript_view(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let paragraphs = self.video.transcript_paragraphs.clone();
        let selection = self.video.transcript_selection;
        let body = if self.video.transcript.text.is_empty() {
            div()
                .p_4()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(ui.text("暂无可读取的英文全文。请先生成字幕，或从「更多」导入英文字幕。", "Genera subtítulos o impórtalos en inglés desde «Más» para consultar la transcripción."))
                .into_any_element()
        } else {
            let selection_color = cx.theme().selection;
            let render = cx.processor(
                move |this: &mut AppView,
                      index: usize,
                      window: &mut Window,
                      cx: &mut Context<AppView>| {
                    let paragraph = paragraphs.get(index).cloned().unwrap_or_default();
                    let cue_index = this.video.transcript.cue_indices.get(index).copied();
                    let translation = cue_index
                        .and_then(|i| this.video.cues.get(i))
                        .filter(|_| this.video.text_mode == app_state::VideoTextMode::Bilingual)
                        .map(|cue| subtitles::languages(std::slice::from_ref(cue)).1)
                        .filter(|text| !text.is_empty());
                    let skill_ranges = this.skill_match_ranges(&paragraph);
                    let runs = transcript_runs(
                        &paragraph,
                        selection,
                        index,
                        window,
                        selection_color,
                        &skill_ranges,
                        design::skill_accent(cx),
                    );
                    let hint = this.learning_skill_hint(
                        &format!("transcript-{index}"),
                        paragraph.as_ref(),
                        cx,
                    );
                    div()
                        .w_full()
                        .pb_3()
                        .text_size(px(16.))
                        .line_height(px(24.))
                        .child(
                            div()
                                .id(("transcript-english", index))
                                .cursor_pointer()
                                .child(StyledText::new(paragraph).with_runs(runs))
                                .on_click(cx.listener(
                                    move |this, event: &ClickEvent, window, cx| {
                                        if this.video.transcript_selection.is_none()
                                            && let Some(i) = cue_index
                                            && event.click_count() == 1
                                        {
                                            this.handle(Action::VideoPlayCue(i), window, cx);
                                        }
                                    },
                                ))
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                        this.lookup_transcript_word(
                                            index,
                                            event.position,
                                            window,
                                            cx,
                                        );
                                    }),
                                ),
                        )
                        .when_some(translation, |v, text| {
                            v.child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(text),
                            )
                        })
                        .when_some(hint, |v, hint| {
                            v.child(div().pt_1().flex().justify_end().child(hint))
                        })
                        .into_any_element()
                },
            );
            gpui::list(self.video.transcript_scroll.clone(), render)
                .size_full()
                .into_any_element()
        };
        div()
            .id("video-english-panel")
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id(("video-transcript-scroll", self.video.transcript_revision))
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .track_focus(&self.video.transcript_focus)
                    .key_context("VideoTranscript")
                    .on_action(cx.listener(|this, _: &CopySubtitleSelection, _, cx| {
                        if let Some(text) = this.transcript_selection_text() {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                        }
                        cx.stop_propagation();
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            if let Some(position) =
                                this.transcript_position_at(event.position, window)
                            {
                                this.assistant.last_source =
                                    crate::assistant_ui::SelectionSource::Transcript;
                                this.video.transcript_drag_anchor = Some(position);
                                this.video.transcript_selection = None;
                                window.focus(&this.video.transcript_focus, cx);
                                cx.notify();
                            }
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                        if !event.dragging() {
                            return;
                        }
                        let Some(anchor) = this.video.transcript_drag_anchor else {
                            return;
                        };
                        let focus = this.transcript_position_at(event.position, window);
                        if let Some(focus) = focus {
                            this.video.transcript_selection =
                                (focus != anchor).then_some(TranscriptSelection { anchor, focus });
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseUpEvent, _, cx| {
                            if this.video.transcript_drag_anchor.take().is_some()
                                && this
                                    .video
                                    .transcript_selection
                                    .is_some_and(|selection| selection.anchor == selection.focus)
                            {
                                this.video.transcript_selection = None;
                            }
                            cx.notify();
                        }),
                    )
                    .child(body)
                    .child(Scrollbar::vertical(&self.video.transcript_scroll)),
            )
            .into_any_element()
    }
}
