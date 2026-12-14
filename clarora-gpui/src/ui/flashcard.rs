//! Module pages consume view data; they do not refresh the repository.
use crate::*;

impl AppView {
    /// Load notes only when the visible card changed. Periodic snapshot
    /// accepts for the same card keep the current draft untouched.
    pub(crate) fn sync_card_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(card) = self.current_card() else {
            self.card_notes.loaded_target = None;
            self.card_notes.note.clear();
            self.card_notes.annotations.clear();
            self.card_notes.adding_annotation = false;
            self.card_notes.editing_annotation = None;
            self.set(crate::InputKey::CardNote, String::new(), window, cx);
            self.clear_card_annotation_form(window, cx);
            return;
        };
        let target = clarora_gpui::annotations::card_target_id(&card.kind, &card.id);
        if self.card_notes.loaded_target.as_deref() == Some(target.as_str()) {
            return;
        }
        self.load_card_notes(&card, &target, window, cx);
    }

    fn load_card_notes(
        &mut self,
        card: &Card,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let note = match clarora_gpui::annotations::load_card_note(&self.lib, &card.kind, &card.id)
        {
            Ok(note) => note,
            Err(error) => {
                eprintln!("无法读取整卡笔记：{error:#}");
                String::new()
            }
        };
        let annotations = match clarora_gpui::annotations::list(
            &self.lib,
            clarora_gpui::annotations::CARD,
            target,
        ) {
            Ok(annotations) => annotations,
            Err(error) => {
                eprintln!("无法读取闪卡批注：{error:#}");
                Vec::new()
            }
        };
        self.card_notes.loaded_target = Some(target.to_string());
        self.card_notes.note = note.clone();
        self.card_notes.annotations = annotations;
        self.card_notes.adding_annotation = false;
        self.card_notes.editing_annotation = None;
        // The note input always mirrors this card, never the previous draft.
        self.set(crate::InputKey::CardNote, note, window, cx);
        self.set(
            crate::InputKey::CardAnnotationQuote,
            String::new(),
            window,
            cx,
        );
        self.set(
            crate::InputKey::CardAnnotationNote,
            String::new(),
            window,
            cx,
        );
    }

    /// Force a fresh read when the panel opens, so it always reflects the
    /// saved card even after a restore or an external edit.
    pub(crate) fn reload_card_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(card) = self.current_card() else {
            self.reset_card_notes(window, cx);
            return;
        };
        let target = clarora_gpui::annotations::card_target_id(&card.kind, &card.id);
        self.load_card_notes(&card, &target, window, cx);
    }

    /// Drop the previous card's notes while a new scope's list is loading, so
    /// even one intermediate frame cannot show notes for another card.
    pub(crate) fn reset_card_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.card_notes.loaded_target = None;
        self.card_notes.note.clear();
        self.card_notes.annotations.clear();
        self.card_notes.adding_annotation = false;
        self.card_notes.editing_annotation = None;
        self.set(crate::InputKey::CardNote, String::new(), window, cx);
        self.clear_card_annotation_form(window, cx);
    }

    /// Refresh the phrase list without touching an unsaved note draft.
    pub(crate) fn reload_card_annotations(&mut self) {
        let Some(card) = self.current_card() else {
            self.card_notes.annotations.clear();
            return;
        };
        let target = clarora_gpui::annotations::card_target_id(&card.kind, &card.id);
        self.card_notes.annotations = match clarora_gpui::annotations::list(
            &self.lib,
            clarora_gpui::annotations::CARD,
            &target,
        ) {
            Ok(annotations) => annotations,
            Err(error) => {
                eprintln!("无法读取闪卡批注：{error:#}");
                Vec::new()
            }
        };
        self.card_notes.loaded_target = Some(target);
    }

    pub(crate) fn clear_card_annotation_form(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.set(
            crate::InputKey::CardAnnotationQuote,
            String::new(),
            window,
            cx,
        );
        self.set(
            crate::InputKey::CardAnnotationNote,
            String::new(),
            window,
            cx,
        );
    }

    fn card_notes_toggle_button(&self, cx: &Context<Self>) -> AnyElement {
        let count = self.card_notes.count();
        let has_notes = count > 0;
        let label = match (has_notes, self.ui_lang) {
            (true, UiLang::Zh) => format!("笔记 · {count}"),
            (true, UiLang::Es) => format!("Notas · {count}"),
            (false, UiLang::Zh) => "笔记".to_string(),
            (false, UiLang::Es) => "Notas".to_string(),
        };
        let button = self
            .button("card-notes-toggle", label, Action::CardNoteToggle, cx)
            .outline()
            .selected(self.card_notes.open)
            .tooltip(self.ui_lang.text(
                "记录整卡笔记与短语批注；有内容时以圆点提示",
                "Notas de la tarjeta y de expresiones; el punto indica contenido guardado",
            ));
        let button = if has_notes {
            button.text_color(design::annotation_accent(cx))
        } else {
            button
        };
        div()
            .relative()
            .flex()
            .items_center()
            .child(button)
            .when(has_notes, |row| {
                row.child(
                    div()
                        .absolute()
                        .top(px(-2.))
                        .left(px(9.))
                        .size(px(6.))
                        .rounded_full()
                        .bg(design::annotation_accent(cx)),
                )
            })
            .into_any_element()
    }

    /// Read-only recap shown only after the answer is revealed, so notes never
    /// spoil active recall.
    fn card_notes_preview(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if self.card_notes.count() == 0 {
            return None;
        }
        let accent = design::annotation_accent(cx);
        let mut preview = div()
            .id("card-notes-preview")
            .flex()
            .flex_col()
            .gap_2()
            .pl_3()
            .py_2()
            .border_l_2()
            .border_color(accent)
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                this.handle(Action::CardNoteToggle, window, cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(accent)
                            .child(self.ui_lang.text("本卡笔记", "Notas de esta tarjeta")),
                    )
                    .child(
                        self.button(
                            "card-notes-preview-edit",
                            self.ui_lang.text("编辑", "Editar"),
                            Action::CardNoteToggle,
                            cx,
                        )
                        .ghost()
                        .xsmall(),
                    ),
            );
        let note = self.card_notes.note.trim();
        if !note.is_empty() {
            preview = preview.child(
                div()
                    .text_sm()
                    .whitespace_normal()
                    .text_color(cx.theme().foreground)
                    .child(note.to_string()),
            );
        }
        if !self.card_notes.annotations.is_empty() {
            preview = preview.child(div().flex().flex_col().gap_1().children(
                self.card_notes.annotations.iter().map(|annotation| {
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .child(
                            div()
                                .flex_shrink_0()
                                .px_2()
                                .rounded_full()
                                .bg(accent.opacity(0.14))
                                .text_xs()
                                .text_color(accent)
                                .child(annotation.quote.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .whitespace_normal()
                                .text_color(cx.theme().foreground)
                                .child(annotation.note.clone()),
                        )
                }),
            ));
        }
        Some(preview.into_any_element())
    }

    /// Expanded editor below the card: one whole-card note plus phrase notes.
    fn card_notes_panel(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let accent = design::annotation_accent(cx);
        let quote = self.value(crate::InputKey::CardAnnotationQuote, cx);
        let annotation_note = self.value(crate::InputKey::CardAnnotationNote, cx);
        let form_open =
            self.card_notes.adding_annotation || self.card_notes.editing_annotation.is_some();
        let mut phrases = div().flex().flex_col().gap_1();
        if self.card_notes.annotations.is_empty() {
            phrases = phrases.child(
                div()
                    .py_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "还没有短语批注。可记下重点短语、搭配或易错用法。",
                        "Aún no hay notas de expresiones. Anota frases clave o errores frecuentes.",
                    )),
            );
        }
        for annotation in &self.card_notes.annotations {
            phrases = phrases.child(
                div()
                    .id(SharedString::from(format!(
                        "card-annotation-row-{}",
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
                                div()
                                    .px_2()
                                    .rounded_full()
                                    .bg(accent.opacity(0.14))
                                    .text_xs()
                                    .text_color(accent)
                                    .child(annotation.quote.clone()),
                            )
                            .child(div().flex_1())
                            .child(
                                self.button(
                                    format!("card-annotation-edit-{}", annotation.id),
                                    ui.text("编辑", "Editar"),
                                    Action::CardAnnotationEdit(annotation.id.clone()),
                                    cx,
                                )
                                .ghost()
                                .xsmall(),
                            )
                            .child(
                                self.button(
                                    format!("card-annotation-delete-{}", annotation.id),
                                    ui.text("删除", "Eliminar"),
                                    Action::CardAnnotationDelete(annotation.id.clone()),
                                    cx,
                                )
                                .ghost()
                                .xsmall(),
                            ),
                    )
                    .child(
                        div()
                            .text_sm()
                            .whitespace_normal()
                            .text_color(cx.theme().foreground)
                            .child(annotation.note.clone()),
                    ),
            );
        }
        let panel = panel(cx)
            .id("card-notes-panel")
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(ui.text("本卡笔记与批注", "Notas de esta tarjeta")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                self.button(
                                    "card-notes-copy",
                                    ui.text("复制笔记", "Copiar notas"),
                                    Action::CardNoteCopy,
                                    cx,
                                )
                                .outline()
                                .xsmall(),
                            )
                            .child(
                                self.button(
                                    "card-notes-collapse",
                                    ui.text("收起", "Cerrar"),
                                    Action::CardNoteToggle,
                                    cx,
                                )
                                .outline()
                                .xsmall(),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text("整卡笔记", "Nota de la tarjeta")),
                    )
                    .child(
                        div()
                            .w_full()
                            .child(Input::new(&self.inputs[crate::InputKey::CardNote]).h(px(88.))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                self.button(
                                    "card-note-save",
                                    ui.text("保存笔记", "Guardar nota"),
                                    Action::CardNoteSave,
                                    cx,
                                )
                                .primary(),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(ui.text(
                                    "支持助记法、例句与易错点；自动随资料备份。",
                                    "Admite reglas, ejemplos y errores; se incluye en las copias.",
                                )),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{} ({})",
                                        ui.text("短语批注", "Notas de expresiones"),
                                        self.card_notes.annotations.len()
                                    )),
                            )
                            .child(
                                self.button(
                                    "card-annotation-add",
                                    ui.text("+ 添加批注", "+ Añadir nota"),
                                    Action::CardAnnotationAdd,
                                    cx,
                                )
                                .outline()
                                .xsmall()
                                .selected(
                                    self.card_notes.adding_annotation
                                        && self.card_notes.editing_annotation.is_none(),
                                ),
                            ),
                    )
                    .child(phrases)
                    .when(form_open, |section| {
                        section.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .p_3()
                                .rounded_lg()
                                .border_1()
                                .border_color(accent.opacity(0.4))
                                .bg(accent.opacity(0.06))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(ui.text("短语或词块", "Frase o expresión")),
                                )
                                .child(Input::new(
                                    &self.inputs[crate::InputKey::CardAnnotationQuote],
                                ))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(ui.text("批注", "Nota")),
                                )
                                .child(Input::new(
                                    &self.inputs[crate::InputKey::CardAnnotationNote],
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .justify_end()
                                        .child(
                                            self.button(
                                                "card-annotation-cancel",
                                                ui.text("取消", "Cancelar"),
                                                Action::CardAnnotationCancel,
                                                cx,
                                            )
                                            .outline()
                                            .small(),
                                        )
                                        .child(
                                            self.button(
                                                "card-annotation-save",
                                                ui.text("保存批注", "Guardar nota"),
                                                Action::CardAnnotationSave,
                                                cx,
                                            )
                                            .primary()
                                            .small()
                                            .disabled(
                                                quote.trim().is_empty()
                                                    || annotation_note.trim().is_empty(),
                                            ),
                                        ),
                                ),
                        )
                    }),
            );
        panel.into_any_element()
    }

    pub(crate) fn handle_card_study_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = event.keystroke.modifiers;
        if !matches!(self.page.as_str(), "flashcard" | "discover" | "saved")
            || window.has_active_dialog(cx)
        {
            return false;
        }
        let contexts = window.context_stack();
        if contexts
            .iter()
            .any(|c| c.contains("Input") || c.contains("PopupMenu"))
        {
            return false;
        }
        if matches!(self.page.as_str(), "flashcard" | "saved")
            && modifiers.alt
            && !modifiers.control
            && !modifiers.platform
            && !modifiers.shift
            && !event.is_held
        {
            let filter = match event.keystroke.key.as_str() {
                "1" => Some("all"),
                "2" => Some("word"),
                "3" => Some("sentence"),
                "4" => Some("clip"),
                "5" => Some("video"),
                "6" => Some("ai"),
                _ => None,
            };
            if let Some(filter) = filter {
                self.handle(Action::Filter(filter.into()), window, cx);
                return true;
            }
        }
        if !matches!(self.page.as_str(), "flashcard" | "discover")
            || !matches!(event.keystroke.key.as_str(), "space" | "r")
            || modifiers.control
            || modifiers.platform
            || modifiers.alt
            || modifiers.shift
        {
            return false;
        }
        let contexts = window.context_stack();
        if contexts
            .iter()
            .any(|c| c.contains("Input") || c.contains("PopupMenu"))
            || !(window.focused(cx) == Some(self.focus.clone())
                || contexts.iter().any(|c| c.contains("StudyCard")))
        {
            return false;
        }
        // A held key must not flood flips/reloads. Empty/loading cards never act
        // on a previous card's media or acquire a hidden back face.
        if !event.is_held && self.cards_ready() && self.current_card().is_some() {
            self.handle(
                if event.keystroke.key == "r" {
                    Action::ReplayCard
                } else {
                    Action::Flip
                },
                window,
                cx,
            );
        }
        true
    }

    fn sentence_composer(&self, cx: &mut Context<Self>) -> AnyElement {
        let editing = self.editing.is_some();
        let front = self.value(crate::InputKey::Front, cx);
        panel(cx)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .flex_wrap()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(
                                if editing {
                                    "编辑卡片"
                                } else {
                                    "添加句子卡"
                                },
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("输入原文，翻译可选；保存后会自动定位到新卡。"),
                            ),
                    )
                    .child(
                        self.button("composer-cancel", "取消", Action::Composer, cx)
                            .ghost(),
                    ),
            )
            .child(self.field(crate::InputKey::Front, "原文 *"))
            .child(self.field(crate::InputKey::Back, "翻译（选填）"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(if editing {
                        self.button("save-edited-card", "保存修改", Action::SaveEditedCard, cx)
                            .primary()
                    } else {
                        self.button("sentence-save", "保存句子卡", Action::SaveSentence, cx)
                            .primary()
                            .disabled(front.trim().is_empty())
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("只填原文也可以保存；保存后可在闪卡中继续补充翻译。"),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn saved_cards_view(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (scope_label, scope_empty) = match self.card_filter.as_str() {
            "word" => ("单词", "「单词」下还没有卡片"),
            "sentence" => ("句子", "「句子」下还没有卡片"),
            "clip" => ("音频片段", "「音频片段」下还没有卡片"),
            "video" => ("视频片段", "「视频片段」下还没有卡片"),
            "ai" => ("AI 问答", "「AI 问答」下还没有卡片"),
            _ => ("全部", "还没有闪卡"),
        };
        let mut view = div().flex().flex_col().gap_4().w_full();
        view = view.child(
            panel(cx).child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .flex_wrap()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("闪卡列表"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "共 {} 张卡片 · 当前「{}」分类",
                                        self.cards.len(),
                                        scope_label
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                self.button(
                                    "saved-review-loop",
                                    if self.review_loop {
                                        "循环复习 ✓"
                                    } else {
                                        "循环复习"
                                    },
                                    Action::ReviewLoop(!self.review_loop),
                                    cx,
                                )
                                .outline()
                                .selected(self.review_loop)
                                .tooltip("开启后最后一张的下一张会回到第一张；关闭则停在最后一张"),
                            )
                            .child(
                                self.button("saved-review", "复习全部卡片", Action::ReviewAll, cx)
                                    .primary(),
                            ),
                    ),
            ),
        );
        view = view.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .flex_wrap()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("分类查看"),
                        )
                        .children(
                            [
                                ("all", "全部", "flashcard"),
                                ("word", "单词", "ocr"),
                                ("sentence", "句子", "sentences"),
                                ("clip", "音频片段", "listening"),
                                ("video", "视频片段", "video"),
                                ("ai", "AI 问答", "discover"),
                            ]
                            .into_iter()
                            .map(|(kind, label, icon)| {
                                self.button(
                                    format!("saved-filter-{kind}"),
                                    label,
                                    Action::Filter(kind.into()),
                                    cx,
                                )
                                .large()
                                .h_9()
                                .px_3()
                                .outline()
                                .icon(Icon::default().path(format!("ui/{icon}.svg")).size(px(15.)))
                            }),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("当前显示：{}", scope_label)),
                ),
        );
        if self.cards.is_empty() {
            view = view.child(
                panel(cx)
                    .child(div().text_lg().child(scope_empty))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "当前查看「{scope_label}」。在闪卡复习或随便学学中创建的卡片会集中显示在这里。"
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .when(self.card_filter != "all", |row| {
                                row.child(
                                    self.button(
                                        "saved-empty-all",
                                        "查看全部",
                                        Action::Filter("all".into()),
                                        cx,
                                    )
                                    .outline(),
                                )
                            })
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                self.button(
                                    "saved-empty-review",
                                    "去闪卡复习",
                                    Action::Page("flashcard".into()),
                                    cx,
                                )
                                .primary(),
                            )
                            .child(
                                self.button(
                                    "saved-empty-import",
                                    "导入词表",
                                    Action::Pick("words".into()),
                                    cx,
                                )
                                .outline(),
                            ),
                    ),
            );
            return view.into_any_element();
        }
        for (index, card) in self.cards.iter().enumerate() {
            let kind = match card.kind.as_str() {
                "word" => "单词",
                "sentence" => "句子",
                "clip" => "音频片段",
                "video" => "视频片段",
                _ => "AI 问答",
            };
            let mut item = panel(cx)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().primary)
                                .child(kind.to_string()),
                        )
                        .when(!card.media.is_empty(), |v| {
                            v.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("含媒体片段"),
                            )
                        }),
                )
                .child(
                    TextView::markdown(
                        SharedString::from(format!("saved-card-front-{index}")),
                        card.front.clone(),
                        window,
                        cx,
                    )
                    .selectable(true),
                );
            if !card.back.trim().is_empty() {
                item = item.child(
                    TextView::markdown(
                        SharedString::from(format!("saved-card-back-{index}")),
                        card.back.clone(),
                        window,
                        cx,
                    )
                    .selectable(true),
                );
            }
            view = view.child(item);
        }
        view.into_any_element()
    }

    pub(crate) fn flashcard_page_view(
        &mut self,
        mut content: Div,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let discover = self.page == "discover";
        // Explain why the due queue can be shorter than the whole scope. The
        // counts arrive with the snapshot; the render path never reads SQLite.
        let queue_hint = if self.due && !discover {
            self.card_summary
                .as_ref()
                .filter(|summary| summary.total_in_scope > 0)
                .map(|summary| match self.ui_lang {
                    UiLang::Zh => format!(
                        "今日待复习 {}（含新卡上限 {}）· 共 {} 张",
                        self.cards.len(),
                        summary.new_cards_limit,
                        summary.total_in_scope
                    ),
                    UiLang::Es => format!(
                        "Pendientes hoy: {} (límite nuevas: {}) · Total: {}",
                        self.cards.len(),
                        summary.new_cards_limit,
                        summary.total_in_scope
                    ),
                })
        } else {
            None
        };
        content = content.child(
                    div()
                        .p_6()
                        .rounded_2xl()
                        .bg(cx.theme().accent)
                        .flex()
                        .justify_between()
                        .items_center()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(div().text_xs().text_color(cx.theme().primary).child(
                                    if discover {
                                        "EXPLORE & LEARN"
                                    } else {
                                        "A LITTLE, EVERY DAY"
                                    },
                                ))
                                .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(
                                    if discover {
                                        "让好奇心，带你学下一句。"
                                    } else {
                                        "把遇见的表达，变成熟悉。"
                                    },
                                ))
                                .when(discover, |hero| {
                                    hero.child(
                                        div()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("从已导入的资料中随机抽取句子、片段和 AI 问答卡，打开就开始。"),
                                    )
                                })
                                .when_some(queue_hint, |hero, hint| {
                                    hero.child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(hint),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_right()
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .text_2xl()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().primary)
                                        .child(self.cards.len().to_string()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(if self.due && !discover {
                                            "待学卡片"
                                        } else {
                                            "可学卡片"
                                        }),
                                ),
                        ),
                );
        if !discover {
            content = content.child(
                div().flex().flex_col().gap_2().child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .flex_wrap()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("复习范围"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .flex_wrap()
                                        .child(
                                            self.button(
                                                "filter-all",
                                                "全部",
                                                Action::Filter("all".into()),
                                                cx,
                                            )
                                            .large()
                                            .h_9()
                                            .px_3()
                                            .outline()
                                            .icon(
                                                Icon::default()
                                                    .path("ui/flashcard.svg")
                                                    .size(px(15.)),
                                            ),
                                        )
                                        .child(
                                            div().w(px(1.)).h(px(22.)).bg(cx.theme().border).mx_1(),
                                        )
                                        .children(
                                            [
                                                ("word", "单词", "ocr"),
                                                ("sentence", "句子", "sentences"),
                                            ]
                                            .into_iter()
                                            .map(
                                                |(kind, label, icon)| {
                                                    self.button(
                                                        format!("filter-{kind}"),
                                                        label,
                                                        Action::Filter(kind.into()),
                                                        cx,
                                                    )
                                                    .large()
                                                    .h_9()
                                                    .px_4()
                                                    .outline()
                                                    .icon(
                                                        Icon::default()
                                                            .path(format!("ui/{icon}.svg"))
                                                            .size(px(15.)),
                                                    )
                                                },
                                            ),
                                        )
                                        .child(
                                            div().w(px(1.)).h(px(22.)).bg(cx.theme().border).mx_1(),
                                        )
                                        .children(
                                            [
                                                ("clip", "音频片段", "listening"),
                                                ("video", "视频片段", "video"),
                                                ("ai", "AI 问答", "discover"),
                                            ]
                                            .into_iter()
                                            .map(
                                                |(kind, label, icon)| {
                                                    self.button(
                                                        format!("filter-{kind}"),
                                                        label,
                                                        Action::Filter(kind.into()),
                                                        cx,
                                                    )
                                                    .large()
                                                    .h_9()
                                                    .px_3()
                                                    .outline()
                                                    .icon(
                                                        Icon::default()
                                                            .path(format!("ui/{icon}.svg"))
                                                            .size(px(15.)),
                                                    )
                                                },
                                            ),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .p_1()
                                .rounded_lg()
                                .bg(cx.theme().muted)
                                .child(
                                    self.button("due", "计划复习", Action::ReviewMode(true), cx)
                                        .large()
                                        .h_9()
                                        .px_4()
                                        .selected(self.due)
                                        .tooltip("只复习今天计划内的卡片"),
                                )
                                .child(
                                    self.button(
                                        "browse",
                                        "自由浏览",
                                        Action::ReviewMode(false),
                                        cx,
                                    )
                                    .large()
                                    .h_9()
                                    .px_4()
                                    .selected(!self.due)
                                    .tooltip("浏览当前范围内的全部卡片"),
                                ),
                        ),
                ),
            );
        }
        if !discover && (self.composer_open || self.editing.is_some()) {
            content = content.child(self.sentence_composer(cx));
        }
        content = content.child(
            div()
                .flex()
                .gap_2()
                .flex_wrap()
                .child(self.button("previous", "← 上一张", Action::Previous, cx))
                .child(self.button("next", "下一张 →", Action::Next, cx).primary())
                .child(
                    self.button(
                        "review-loop",
                        if self.review_loop {
                            "循环复习 ✓"
                        } else {
                            "循环复习"
                        },
                        Action::ReviewLoop(!self.review_loop),
                        cx,
                    )
                    .outline()
                    .selected(self.review_loop)
                    .tooltip("开启后最后一张的下一张会回到第一张；关闭则停在最后一张"),
                )
                .child(self.button("favorite", "收藏 / 取消", Action::Favorite, cx))
                .child(format!(
                    "{} / {}",
                    if self.cards.is_empty() {
                        0
                    } else {
                        self.index + 1
                    },
                    self.cards.len()
                )),
        );
        if discover {
            content = content.child(
                div()
                    .flex()
                    .gap_2()
                    .child(self.button("discover-all", "全部内容", Action::Saved(false), cx))
                    .child(self.button("discover-saved", "我的收藏", Action::Saved(true), cx)),
            );
        }
        if let Some(card) = self.current_card() {
            let back = if self.revealed {
                if card.back.trim().is_empty() {
                    "暂无翻译 · 点击「编辑此卡」可随时补充".into()
                } else {
                    card.back.clone()
                }
            } else {
                "按空格键翻面查看释义".into()
            };
            // Notes stay hidden before the answer is revealed, then appear as a
            // quiet recap that never pushes the card content aside.
            let notes_preview = (self.revealed && !self.card_notes.open)
                .then(|| self.card_notes_preview(cx))
                .flatten();
            content = content.child(
                div()
                    .id("study-card")
                    .key_context("StudyCard")
                    .p_8()
                    .min_h(px(310.))
                    .rounded_2xl()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .shadow_sm()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .text_xs()
                                    .text_color(cx.theme().primary)
                                    .child({
                                        let (icon, label) = match card.kind.as_str() {
                                            "word" => ("ocr", "单词"),
                                            "sentence" => ("sentences", "句子"),
                                            "clip" => ("listening", "音频片段"),
                                            "video" => ("video", "视频片段"),
                                            _ => ("discover", "AI 问答"),
                                        };
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(design::icon(icon, cx.theme().primary))
                                            .child(label)
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{:02}  /  {:02}",
                                        self.index + 1,
                                        self.cards.len()
                                    )),
                            ),
                    )
                    .child({
                        let front = div()
                            .relative()
                            .py_4()
                            .text_size(px(if card.kind == "word" { 36. } else { 23. }))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(
                                TextView::markdown("card-front", card.front.clone(), window, cx)
                                    .selectable(true),
                            );
                        #[cfg(debug_assertions)]
                        let front = front.children(flashcard_shortcut_probe::front_probe());
                        front
                    })
                    .child(
                        div().text_color(cx.theme().muted_foreground).child(
                            TextView::markdown("card-back", back, window, cx).selectable(true),
                        ),
                    )
                    .when_some(notes_preview, |card_view, preview| {
                        card_view.child(preview)
                    })
                    .child(
                        div()
                            .mt_4()
                            .pt_5()
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if self.revealed {
                                        "空格键：收起答案"
                                    } else {
                                        "空格键：查看答案"
                                    })
                                    .when(!card.media.is_empty(), |hint| {
                                        hint.child("R 键：重播本卡音频")
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child({
                                        let quote_text = if self.revealed
                                            && !card.back.trim().is_empty()
                                        {
                                            format!("{}\n{}", card.front.trim(), card.back.trim())
                                        } else {
                                            card.front.trim().to_string()
                                        };
                                        self.button(
                                            "card-ask-ai",
                                            "✦ 问 AI",
                                            Action::AssistantQuote(
                                                clarora_gpui::assistant::Reference {
                                                    text: quote_text,
                                                    kind: clarora_gpui::assistant::ReferenceKind::Plain,
                                                    source: Some(format!(
                                                        "card:{}:{}",
                                                        card.kind, card.id
                                                    )),
                                                    revision: None,
                                                },
                                            ),
                                            cx,
                                        )
                                        .outline()
                                        .disabled(card.front.trim().is_empty())
                                        .tooltip("引用本张闪卡原文并打开学习助手提问")
                                    })
                                    .child(self.card_notes_toggle_button(cx))
                                    .child(
                                        self.button(
                                            "flip",
                                            if self.revealed {
                                                "收起答案"
                                            } else {
                                                "查看答案  →"
                                            },
                                            Action::Flip,
                                            cx,
                                        )
                                        .primary()
                                        .tooltip("空格键：查看或收起答案"),
                                    ),
                            ),
                    ),
            );
            if self.card_notes.open {
                content = content.child(self.card_notes_panel(cx));
            }
            if !card.media.is_empty() {
                if card.kind == "video" {
                    content = content.child(
                        div()
                            .id("card-video-picture")
                            .relative()
                            .w_full()
                            .h(px(300.))
                            .overflow_hidden()
                            .bg(rgb(0x090e0c))
                            .child(self.video_viewport_probe(cx))
                            .when_some(
                                self.media
                                    .snapshot
                                    .frame
                                    .clone()
                                    .filter(|_| self.media.snapshot.path == card.media),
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
                            ),
                    );
                }
                content = content.child(self.transport(cx));
            }
            if !discover && self.due {
                content = content.child(
                    div().flex().flex_wrap().gap_3().children(
                        [
                            ("again", "忘了 · 10 分钟"),
                            ("hard", "模糊"),
                            ("good", "认识"),
                        ]
                        .into_iter()
                        .map(|(grade, label)| {
                            self.button(
                                format!("grade-{grade}"),
                                label,
                                Action::Grade(grade.into()),
                                cx,
                            )
                            .disabled(!self.revealed)
                        }),
                    ),
                );
            }
        } else {
            let scope = match self.card_filter.as_str() {
                "word" => "单词",
                "sentence" => "句子",
                "clip" => "音频片段",
                "video" => "视频片段",
                "ai" => "AI 问答",
                _ => "全部",
            };
            let (headline, detail) = if discover {
                (
                    "还没有学习内容".to_string(),
                    "请导入词条、句子或带字幕的音频。".to_string(),
                )
            } else if self.due {
                (
                    format!("「{scope}」今日计划中没有可复习卡片"),
                    "可能已经完成，或今日新卡额度已用完；可切换自由浏览继续查看。".to_string(),
                )
            } else {
                (
                    format!("「{scope}」还没有可复习的卡片"),
                    "先导入对应资料，或切回全部类型。".to_string(),
                )
            };
            let mut empty = panel(cx)
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(headline),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(detail),
                );
            if !discover {
                empty = empty.child(
                    div()
                        .flex()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            self.button("empty-add-sentence", "＋ 添加句子", Action::Composer, cx)
                                .primary(),
                        )
                        .when(self.due, |row| {
                            row.child(self.button(
                                "empty-free-browse",
                                "自由浏览",
                                Action::ReviewMode(false),
                                cx,
                            ))
                        })
                        .when(self.card_filter != "all", |row| {
                            row.child(self.button(
                                "empty-all-scope",
                                "查看全部类型",
                                Action::Filter("all".into()),
                                cx,
                            ))
                        })
                        .child(self.button(
                            "empty-import-words",
                            "导入词表",
                            Action::Pick("words".into()),
                            cx,
                        )),
                );
            }
            content = content.child(empty);
        }
        content = content.child(
            div()
                .flex()
                .gap_2()
                .flex_wrap()
                .child(self.button("import-words", "导入文本", Action::Pick("words".into()), cx))
                .child(self.button(
                    "import-dir",
                    "导入目录",
                    Action::Pick("directory".into()),
                    cx,
                ))
                .child(self.button("import-anki", "Anki 导入", Action::Pick("anki".into()), cx)),
        );
        if !discover {
            content = content.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(self.button("edit-card", "编辑此卡", Action::EditCard, cx))
                    .child(self.button("suspend-card", "暂停此卡复习", Action::Suspend(true), cx))
                    .child(self.button("resume-card", "恢复此卡复习", Action::Suspend(false), cx)),
            );
        }
        content
    }
}
