//! Inline annotation editor bubble and the timeline section of the note panel.
use super::*;
use clarora_gpui::annotations::{self, Anchor};

impl AppView {
    /// Reload annotations only when the current media target changes.
    pub(super) fn sync_audio_annotations(&mut self) {
        if self.audio.annotation_audio_id == self.audio.current_id {
            return;
        }
        self.audio.annotation_audio_id = self.audio.current_id.clone();
        self.audio.annotation_editor = None;
        self.audio.annotation_bubble = None;
        self.audio.annotation_cards.clear();
        self.audio.annotations = self.load_annotations();
        self.audio.linked_card_notes = self.load_linked_card_notes();
        self.refresh_annotation_placements();
    }

    fn load_annotations(&self) -> Vec<annotations::Annotation> {
        if self.audio.current_id.is_empty() {
            return Vec::new();
        }
        match annotations::list(&self.lib, annotations::AUDIO, &self.audio.current_id) {
            Ok(annotations) => annotations,
            Err(error) => {
                eprintln!("无法读取批注：{error:#}");
                Vec::new()
            }
        }
    }

    fn load_linked_card_notes(&self) -> Vec<annotations::LinkedCardNote> {
        if self.audio.current_id.is_empty() {
            return Vec::new();
        }
        match annotations::linked_card_notes(&self.lib, annotations::AUDIO, &self.audio.current_id)
        {
            Ok(notes) => notes,
            Err(error) => {
                eprintln!("无法读取关联闪卡笔记：{error:#}");
                Vec::new()
            }
        }
    }

    pub(super) fn reload_annotations(&mut self) {
        self.audio.annotation_audio_id = self.audio.current_id.clone();
        self.audio.annotations = self.load_annotations();
        self.audio.linked_card_notes = self.load_linked_card_notes();
        self.refresh_annotation_placements();
    }

    /// Recompute the cue → underline map once per annotation/cue change.
    pub(super) fn refresh_annotation_placements(&mut self) {
        self.audio.annotation_placements =
            annotations::placements(&self.audio.annotations, &self.audio.cues);
    }

    pub(super) fn annotation(&self, id: &str) -> Option<annotations::Annotation> {
        self.audio
            .annotations
            .iter()
            .find(|annotation| annotation.id == id)
            .cloned()
    }

    /// Build an anchor from the current subtitle selection (supporting multi-cue phrases).
    pub(super) fn selected_annotation_anchor(&self) -> Option<Anchor> {
        if self.page != "listening" || self.audio.blind.enabled || self.audio.current_id.is_empty()
        {
            return None;
        }
        let (first, last, quote, cue_text) = self.subtitle_text.borrow().annotation_selection()?;
        let first_cue = self.audio.cues.get(first)?;
        let last_cue = self.audio.cues.get(last).unwrap_or(first_cue);
        Some(Anchor {
            start: first_cue.start,
            end: last_cue.end,
            quote,
            cue_text,
        })
    }

    pub(super) fn start_annotation_editor(
        &mut self,
        existing: Option<&str>,
        anchor: Anchor,
        position: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Editing the same cue + phrase updates the existing annotation instead
        // of creating a second underline underneath the first.
        let target = existing.map(str::to_owned).or_else(|| {
            annotations::duplicate(&self.audio.annotations, &anchor).map(|a| a.id.clone())
        });
        let (id, note) = target
            .as_deref()
            .and_then(|id| self.annotation(id))
            .map(|annotation| (Some(annotation.id), annotation.note))
            .unwrap_or((None, String::new()));
        self.set(crate::InputKey::AudioAnnotation, note, window, cx);
        self.audio.annotation_bubble = None;
        self.assistant.offer = None;
        self.audio.annotation_editor = Some(app_state::AnnotationEditor {
            id,
            anchor,
            position,
        });
        let focus = self.inputs[crate::InputKey::AudioAnnotation]
            .read(cx)
            .focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(super) fn annotation_editor_view(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let editor = self.audio.annotation_editor.as_ref()?;
        let ui = self.ui_lang;
        let viewport = window.viewport_size();
        let width = 380.;
        let left = editor
            .position
            .map(|position| position.x.min(viewport.width - px(width + 16.)).max(px(8.)))
            .unwrap_or_else(|| px(((f32::from(viewport.width) - width) / 2.).max(8.)));
        let top = editor
            .position
            .map(|position| position.y + px(44.))
            .unwrap_or(px(88.))
            .min(viewport.height - px(180.))
            .max(px(8.));
        let quote = editor.anchor.quote.trim();
        let time = annotations::clock(editor.anchor.start);
        Some(
            div()
                .id("audio-annotation-editor")
                .absolute()
                .left(left)
                .top(top)
                .w(px(width))
                .occlude()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded_lg()
                .bg(cx.theme().background)
                .border_1()
                .border_color(design::annotation_accent(cx))
                .shadow_lg()
                .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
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
                                .bg(design::annotation_accent(cx).opacity(0.14))
                                .text_color(design::annotation_accent(cx))
                                .child(time),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(cx.theme().foreground)
                                .child(if quote.is_empty() {
                                    ui.text("新批注", "Nueva nota").to_string()
                                } else {
                                    quote.to_string()
                                }),
                        ),
                )
                .child(Input::new(&self.inputs[crate::InputKey::AudioAnnotation]).small())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(
                            self.button(
                                "audio-annotation-cancel",
                                ui.text("取消", "Cancelar"),
                                Action::AudioAnnotationCancel,
                                cx,
                            )
                            .ghost()
                            .small(),
                        )
                        .child(
                            self.button(
                                "audio-annotation-save",
                                ui.text("保存批注", "Guardar nota"),
                                Action::AudioAnnotationSave,
                                cx,
                            )
                            .primary()
                            .small(),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn annotation_bubble_view(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (id, position) = self.audio.annotation_bubble.as_ref()?;
        let annotation = self.annotation(id)?;
        let ui = self.ui_lang;
        let viewport = window.viewport_size();
        let width = 320.;
        let left = position.x.min(viewport.width - px(width + 16.)).max(px(8.));
        let top = (position.y + px(26.))
            .min(viewport.height - px(200.))
            .max(px(8.));
        let flashcarded = self.audio.annotation_cards.contains(&annotation.id);
        Some(
            div()
                .id("audio-annotation-bubble")
                .absolute()
                .left(left)
                .top(top)
                .w(px(width))
                .occlude()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded_lg()
                .bg(cx.theme().background)
                .border_1()
                .border_color(design::annotation_accent(cx))
                .shadow_lg()
                .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            self.button(
                                format!("audio-annotation-bubble-seek-{}", annotation.id),
                                annotations::clock(annotation.start),
                                Action::SeekTo(annotation.start),
                                cx,
                            )
                            .ghost()
                            .xsmall()
                            .text_color(design::annotation_accent(cx)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(cx.theme().foreground)
                                .child(annotation.quote.clone()),
                        )
                        .child(
                            self.button(
                                "audio-annotation-bubble-close",
                                "✕",
                                Action::AudioAnnotationCancel,
                                cx,
                            )
                            .ghost()
                            .xsmall(),
                        ),
                )
                .child(
                    div()
                        .id("audio-annotation-bubble-body")
                        .max_h(px(200.))
                        .overflow_y_scroll()
                        .text_sm()
                        .whitespace_normal()
                        .text_color(cx.theme().foreground)
                        .child(annotation.note.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            self.button(
                                format!("audio-annotation-bubble-edit-{}", annotation.id),
                                ui.text("编辑", "Editar"),
                                Action::AudioAnnotationEdit(annotation.id.clone(), Some(*position)),
                                cx,
                            )
                            .ghost()
                            .xsmall(),
                        )
                        .child(
                            self.button(
                                format!("audio-annotation-bubble-card-{}", annotation.id),
                                if flashcarded {
                                    ui.text("已转闪卡", "Tarjeta creada")
                                } else {
                                    ui.text("转闪卡", "Crear tarjeta")
                                },
                                Action::AudioAnnotationFlashcard(annotation.id.clone()),
                                cx,
                            )
                            .ghost()
                            .xsmall()
                            .disabled(flashcarded),
                        )
                        .child(div().flex_1())
                        .child(
                            self.button(
                                format!("audio-annotation-bubble-delete-{}", annotation.id),
                                ui.text("删除", "Eliminar"),
                                Action::AudioAnnotationDelete(annotation.id.clone()),
                                cx,
                            )
                            .ghost()
                            .xsmall(),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Timeline annotation list shown under the freeform note field.
    pub(super) fn audio_annotations_section(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let mut list = div().flex().flex_col();
        if self.audio.annotations.is_empty() {
            list = list.child(
                div()
                    .py_2()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "还没有批注。在字幕中拖选词句，点「批注」即可按时间记录。",
                        "Aún no hay notas. Selecciona texto en los subtítulos y pulsa «Anotar».",
                    )),
            );
        }
        for annotation in &self.audio.annotations {
            let flashcarded = self.audio.annotation_cards.contains(&annotation.id);
            list = list.child(
                div()
                    .id(SharedString::from(format!(
                        "audio-annotation-row-{}",
                        annotation.id
                    )))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                self.button(
                                    format!("audio-annotation-seek-{}", annotation.id),
                                    annotations::clock(annotation.start),
                                    Action::SeekTo(annotation.start),
                                    cx,
                                )
                                .ghost()
                                .xsmall()
                                .text_color(design::annotation_accent(cx)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_normal()
                                    .child(annotation.quote.clone()),
                            ),
                    )
                    .child(
                        div()
                            .text_sm()
                            .whitespace_normal()
                            .text_color(cx.theme().foreground)
                            .child(annotation.note.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                self.button(
                                    format!("audio-annotation-edit-{}", annotation.id),
                                    ui.text("编辑", "Editar"),
                                    Action::AudioAnnotationEdit(annotation.id.clone(), None),
                                    cx,
                                )
                                .ghost()
                                .xsmall(),
                            )
                            .child(
                                self.button(
                                    format!("audio-annotation-card-{}", annotation.id),
                                    if flashcarded {
                                        ui.text("已转闪卡", "Tarjeta creada")
                                    } else {
                                        ui.text("转闪卡", "Crear tarjeta")
                                    },
                                    Action::AudioAnnotationFlashcard(annotation.id.clone()),
                                    cx,
                                )
                                .ghost()
                                .xsmall()
                                .disabled(flashcarded),
                            )
                            .child(div().flex_1())
                            .child(
                                self.button(
                                    format!("audio-annotation-delete-{}", annotation.id),
                                    ui.text("删除", "Eliminar"),
                                    Action::AudioAnnotationDelete(annotation.id.clone()),
                                    cx,
                                )
                                .ghost()
                                .xsmall(),
                            ),
                    ),
            );
        }
        let mut section = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().muted_foreground)
                            .child(match ui {
                                UiLang::Zh => {
                                    format!("时间轴批注 · {}", self.audio.annotations.len())
                                }
                                UiLang::Es => {
                                    format!(
                                        "Notas de la línea de tiempo · {}",
                                        self.audio.annotations.len()
                                    )
                                }
                            }),
                    )
                    .child(div().flex_1()),
            )
            .child(list);
        if !self.audio.linked_card_notes.is_empty() {
            let accent = design::annotation_accent(cx);
            let heading = match ui {
                UiLang::Zh => format!("关联闪卡笔记（{}）", self.audio.linked_card_notes.len()),
                UiLang::Es => format!(
                    "Notas de tarjetas asociadas ({})",
                    self.audio.linked_card_notes.len()
                ),
            };
            section = section.child(
                div()
                    .mt_2()
                    .pt_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(accent)
                            .child(heading),
                    )
                    .children(self.audio.linked_card_notes.iter().map(|note| {
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(annotations::clock(note.start))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(cx.theme().foreground)
                                            .child(note.front.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .whitespace_normal()
                                    .text_color(cx.theme().foreground)
                                    .child(note.note.clone()),
                            )
                    })),
            );
        }
        section.into_any_element()
    }
}
