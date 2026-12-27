//! Module pages consume view data; they do not refresh the repository.
use crate::*;

#[cfg(debug_assertions)]
fn note_probe_wrap(name: &'static str, element: impl IntoElement + 'static) -> AnyElement {
    if !flashcard_shortcut_probe::note_probe_active() {
        return element.into_any_element();
    }
    div()
        .on_children_prepainted(move |children, _, _| {
            if let Some(bounds) = children.first() {
                flashcard_shortcut_probe::record_note_probe(name, *bounds);
            }
        })
        .child(element)
        .into_any_element()
}

impl AppView {
    /// Resolve review/source context for the visible card. This runs only when
    /// the card changes (never from `render`) so the menu can show suspension
    /// state and an original-media jump without querying SQLite per frame.
    pub(crate) fn sync_card_context(&mut self) {
        let Some(card) = self.current_card() else {
            self.card_context.loaded = None;
            self.card_context.suspended = false;
            self.card_context.source = None;
            self.card_context.grade_preview = None;
            self.card_delete_confirm = false;
            return;
        };
        let target = format!("{}:{}", card.kind, card.id);
        if self.card_context.loaded.as_deref() == Some(target.as_str()) {
            return;
        }
        self.card_context.loaded = Some(target);
        self.card_delete_confirm = false;
        self.card_context.grade_preview = self.lib.grade_preview(&card).ok();
        self.card_context.suspended = self
            .lib
            .rows(
                "SELECT suspended FROM review_schedule WHERE card_kind=? AND card_id=?",
                &[card.kind.clone().into(), card.id.clone().into()],
            )
            .ok()
            .and_then(|rows| rows.first().cloned())
            .is_some_and(|row| text(&row, "suspended") != "0");
        self.card_context.source =
            match clip_marks::origin_for_card(&self.lib, &card.kind, &card.id) {
                Ok(origin) => origin
                    .as_ref()
                    .and_then(|origin| self.card_source_link(origin)),
                Err(error) => {
                    eprintln!("无法读取闪卡原文来源：{error:#}");
                    None
                }
            };
    }

    fn card_source_link(&self, origin: &clip_marks::Origin) -> Option<app_state::CardSourceLink> {
        if !origin.start.is_finite() || origin.start < 0. {
            return None;
        }
        match origin.source.page.as_str() {
            "listening" => {
                let rows = self
                    .lib
                    .rows(
                        "SELECT practice_id FROM listening_audios WHERE id=?",
                        &[origin.source.key.clone().into()],
                    )
                    .ok()?;
                let row = rows.first()?;
                Some(app_state::CardSourceLink::Audio {
                    audio_id: origin.source.key.clone(),
                    practice_id: text(row, "practice_id"),
                    start: origin.start,
                })
            }
            "video" => {
                let (path, start) =
                    clarora_gpui::annotations::resolve_card_video_source(&self.lib, origin)
                        .ok()??;
                Some(app_state::CardSourceLink::Video { path, start })
            }
            _ => None,
        }
    }

    /// Load notes only when the visible card changed. Periodic snapshot
    /// accepts for the same card keep the current draft untouched.
    pub(crate) fn sync_card_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_card_context();
        let Some(card) = self.current_card() else {
            self.card_notes.loaded_target = None;
            self.card_notes.linked_target = None;
            self.clear_card_notes_scroll();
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
        self.clear_card_notes_scroll();
        let note = match clarora_gpui::annotations::load_card_note(&self.lib, &card.kind, &card.id)
        {
            Ok(note) => note,
            Err(error) => {
                eprintln!("无法读取整卡笔记：{error:#}");
                String::new()
            }
        };
        let (linked, annotations) =
            match clarora_gpui::annotations::list_for_card(&self.lib, &card.kind, &card.id) {
                Ok(resolved) => resolved,
                Err(error) => {
                    eprintln!("无法读取闪卡批注：{error:#}");
                    (
                        clarora_gpui::annotations::CardAnnotationTarget::CardOnly {
                            target_id: target.to_string(),
                        },
                        Vec::new(),
                    )
                }
            };
        self.card_notes.loaded_target = Some(target.to_string());
        self.card_notes.linked_target = Some(linked);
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
        self.clear_card_notes_scroll();
        self.card_notes.linked_target = None;
        self.card_notes.note.clear();
        self.card_notes.annotations.clear();
        self.card_notes.adding_annotation = false;
        self.card_notes.editing_annotation = None;
        self.set(crate::InputKey::CardNote, String::new(), window, cx);
        self.clear_card_annotation_form(window, cx);
    }

    /// Drop the cached card annotations when another page changed the same
    /// source media, so the next snapshot re-reads the shared rows.
    pub(crate) fn invalidate_card_notes_for_media(&mut self, target_kind: &str, target_id: &str) {
        if matches!(
            &self.card_notes.linked_target,
            Some(clarora_gpui::annotations::CardAnnotationTarget::LinkedMedia {
                target_kind: kind,
                target_id: id,
                ..
            }) if kind == target_kind && id == target_id
        ) {
            self.card_notes.loaded_target = None;
        }
    }

    /// Refresh the phrase list without touching an unsaved note draft.
    pub(crate) fn reload_card_annotations(&mut self) {
        let Some(card) = self.current_card() else {
            self.card_notes.annotations.clear();
            self.card_notes.linked_target = None;
            return;
        };
        let target = clarora_gpui::annotations::card_target_id(&card.kind, &card.id);
        match clarora_gpui::annotations::list_for_card(&self.lib, &card.kind, &card.id) {
            Ok((linked, annotations)) => {
                self.card_notes.linked_target = Some(linked);
                self.card_notes.annotations = annotations;
            }
            Err(error) => {
                eprintln!("无法读取闪卡批注：{error:#}");
                self.card_notes.annotations.clear();
            }
        }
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

    pub(crate) fn clear_card_notes_scroll(&mut self) {
        self.card_notes.scroll_request = None;
        self.card_notes.scroll_armed = false;
        *self.card_notes.panel_bounds.borrow_mut() = None;
    }

    fn card_notes_panel_visible(&self) -> bool {
        if !matches!(self.page.as_str(), "flashcard" | "discover") || !self.card_notes.open {
            return false;
        }
        let Some(card) = self.current_card() else {
            return false;
        };
        // Notes can quote the answer; keep both the entry and panel hidden
        // until the card is flipped (and during blind listening).
        self.revealed && !self.card_blind_active_for(&card)
    }

    /// Whether the notes entry is offered on the current card face.
    pub(crate) fn card_notes_entry_visible(&self) -> bool {
        if !matches!(self.page.as_str(), "flashcard" | "discover") {
            return false;
        }
        let Some(card) = self.current_card() else {
            return false;
        };
        // Once the answer is collapsed, the entry must disappear as well so a
        // previously opened note cannot advertise or leak its content.
        self.revealed && !self.card_blind_active_for(&card)
    }

    /// Exact text the AI reference button attaches for this card face. Keeping
    /// one helper prevents UI labels, quotes and background context drifting
    /// apart and prevents hidden answers leaking before the flip.
    pub(crate) fn card_quote_text(&self, card: &Card) -> String {
        if self.card_blind_active_for(card) {
            return String::new();
        }
        let zh_first = self.card_play_mode.is_chinese_first();
        let has_zh = !card.back.trim().is_empty();
        if zh_first && !self.revealed && has_zh {
            return card.back.trim().to_string();
        }
        if self.revealed && !card.back.trim().is_empty() {
            format!("{}\n{}", card.front.trim(), card.back.trim())
        } else {
            card.front.trim().to_string()
        }
    }

    fn card_quote_tooltip(&self, card: &Card) -> String {
        if self.card_blind_active_for(card) {
            return self
                .ui_lang
                .text(
                    "盲听阶段不引用文字，翻面或提前显示后再提问",
                    "Durante la escucha a ciegas no se cita texto",
                )
                .to_string();
        }
        let zh_first = self.card_play_mode.is_chinese_first();
        if zh_first && !self.revealed && !card.back.trim().is_empty() {
            self.ui_lang
                .text(
                    "引用当前中文提示并打开学习助手提问",
                    "Cita el aviso en chino y abre el asistente",
                )
                .to_string()
        } else if self.revealed {
            self.ui_lang
                .text(
                    "引用当前卡片原文与释义并打开学习助手提问",
                    "Cita el original y la traducción de la tarjeta",
                )
                .to_string()
        } else {
            self.ui_lang
                .text(
                    "引用卡片正面原文并打开学习助手提问",
                    "Cita el texto visible de la tarjeta y abre el asistente",
                )
                .to_string()
        }
    }

    pub(crate) fn is_favorite_card(&self, card: &Card) -> bool {
        self.loads
            .discover_favorites
            .contains(&format!("{}:{}", card.kind, card.id))
    }

    fn grade_preview_label(&self, grade: &str) -> String {
        self.card_context
            .grade_preview
            .as_ref()
            .map(|preview| preview.label(grade).to_string())
            .unwrap_or_else(|| match grade {
                "again" => "10 分钟".into(),
                "hard" => "1 天".into(),
                _ => "4 天".into(),
            })
    }

    fn card_video_picture_height(&self, window: &Window) -> f32 {
        (f32::from(window.viewport_size().height) - 420.).clamp(160., 360.)
    }

    fn card_listen_prompt(&self, has_audio: bool) -> String {
        if has_audio {
            self.ui_lang
                .text(
                    "按空格键听发音，按回车键核对英文",
                    "Pulsa Espacio para escuchar y Enter para comprobar el inglés",
                )
                .to_string()
        } else {
            self.ui_lang
                .text(
                    "按空格键或回车键核对英文",
                    "Pulsa Espacio o Enter para comprobar el inglés",
                )
                .to_string()
        }
    }

    fn review_undo_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if self.page != "flashcard" || !self.due {
            return None;
        }
        let state = self.grade_undo.as_ref()?;
        let elapsed = state.at.elapsed();
        if elapsed >= Duration::from_secs(10) {
            return None;
        }
        let remaining = Duration::from_secs(10).saturating_sub(elapsed);
        let seconds = (remaining.as_millis() as u64).div_ceil(1000);
        let grade_label = match state.grade.as_str() {
            "again" => self.ui_lang.text("忘了", "Olvidé"),
            "hard" => self.ui_lang.text("模糊", "Dudé"),
            _ => self.ui_lang.text("认识", "Sé"),
        };
        let front = state.card.front.trim();
        let mut preview: String = front.chars().take(28).collect();
        if front.chars().count() > 28 {
            preview.push('…');
        }
        let text = format!(
            "{} {} · {} · {}",
            self.ui_lang.text("上一评分：", "Última nota: "),
            grade_label,
            preview,
            self.ui_lang
                .text("Cmd/Ctrl+Z 也可撤销", "Cmd/Ctrl+Z también deshace"),
        );
        Some(
            div()
                .id("review-undo-banner")
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .flex_wrap()
                .px_4()
                .py_2()
                .rounded_xl()
                .border_1()
                .border_color(cx.theme().primary.opacity(0.35))
                .bg(cx.theme().muted)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(160.))
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(text),
                )
                .child(
                    self.button(
                        "review-undo",
                        format!("{}（{seconds}s）", self.ui_lang.text("撤销", "Deshacer")),
                        Action::UndoGrade,
                        cx,
                    )
                    .outline()
                    .xsmall()
                    .tooltip(self.ui_lang.text(
                        "10 秒内可撤销上一评分，最后一张也可以",
                        "Deshace la última nota durante 10 segundos, incluso la última tarjeta",
                    )),
                )
                .into_any_element(),
        )
    }

    fn review_session_bar(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let session = &self.review_session;
        let elapsed = clock(session.elapsed().as_secs_f64());
        let total = session.total();
        div()
            .id("review-session-bar")
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .flex_wrap()
            .px_4()
            .py_2()
            .rounded_xl()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().muted)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .flex_wrap()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(ui.text("本轮计划复习", "Repaso planificado")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_family("ui-monospace")
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "{} {elapsed} · {} {total} · {} {} / {} {} / {} {}",
                                ui.text("用时", "Tiempo"),
                                ui.text("已评", "Evaluadas"),
                                session.again,
                                ui.text("忘了", "olvidé"),
                                session.hard,
                                ui.text("模糊", "dudé"),
                                session.good,
                                ui.text("认识", "sé"),
                            )),
                    ),
            )
            .child(
                self.button(
                    "end-review-session",
                    ui.text("结束本轮", "Terminar ronda"),
                    Action::EndReviewSession,
                    cx,
                )
                .outline()
                .xsmall()
                .tooltip(ui.text(
                    "结束本轮复习并查看总结",
                    "Termina la ronda y muestra el resumen",
                )),
            )
            .into_any_element()
    }

    fn review_summary_panel(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let session = &self.review_session;
        let total = session.total();
        let elapsed = clock(session.elapsed().as_secs_f64());
        let mut grades = div().flex().gap_3().flex_wrap().w_full();
        for (grade, label, count, color) in [
            (
                "again",
                ui.text("忘了", "Olvidé"),
                session.again,
                cx.theme().danger,
            ),
            (
                "hard",
                ui.text("模糊", "Dudé"),
                session.hard,
                cx.theme().primary,
            ),
            (
                "good",
                ui.text("认识", "Sé"),
                session.good,
                cx.theme().primary,
            ),
        ] {
            grades = grades.child(
                div()
                    .id(SharedString::from(format!("review-summary-{grade}")))
                    .flex_1()
                    .min_w(px(130.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .rounded_xl()
                    .border_1()
                    .border_color(color.opacity(0.4))
                    .bg(color.opacity(0.08))
                    .child(div().text_xs().text_color(color).child(label))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(count.to_string()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{} · {}%",
                                        ui.text("张", "tarjetas"),
                                        session.percent(count)
                                    )),
                            ),
                    ),
            );
        }
        let mut weak_section = div().flex().flex_col().gap_2().w_full().child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!(
                    "{} ({})",
                    ui.text("薄弱卡", "Tarjetas débiles"),
                    session.weak.len()
                )),
        );
        if session.weak.is_empty() {
            weak_section = weak_section.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "本轮没有薄弱卡，继续保持。",
                        "Sin tarjetas débiles en esta ronda.",
                    )),
            );
        } else {
            let mut list = div().flex().flex_col().gap_1().w_full();
            for weak in session.weak.iter().take(6) {
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().primary)
                                .child(weak.kind.clone()),
                        )
                        .child(div().text_sm().child(weak.front.trim().to_string()))
                        .when(!weak.back.trim().is_empty(), |row| {
                            row.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(weak.back.trim().to_string()),
                            )
                        }),
                );
            }
            if session.weak.len() > 6 {
                list = list.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("+{}", session.weak.len() - 6)),
                );
            }
            weak_section = weak_section.child(list);
        }
        let has_weak = !session.weak.is_empty();
        let actions = div()
            .flex()
            .items_center()
            .gap_2()
            .flex_wrap()
            .when(has_weak, |row| {
                row.child(
                    self.button(
                        "weak-cards-practice",
                        format!(
                            "{} ({})",
                            ui.text("再练薄弱卡", "Repasar débiles"),
                            session.weak.len()
                        ),
                        Action::WeakCardsPractice,
                        cx,
                    )
                    .primary()
                    .tooltip(ui.text(
                        "只复习本轮“忘了”和“模糊”的卡片",
                        "Repasa solo las tarjetas falladas o dudosas",
                    )),
                )
            })
            .child({
                let button = self.button(
                    "review-summary-close",
                    ui.text("结束", "Terminar"),
                    Action::CloseReviewSummary,
                    cx,
                );
                if has_weak {
                    button.outline()
                } else {
                    button.primary()
                }
            });
        panel(cx)
            .id("review-summary")
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .flex_wrap()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(ui.text("本轮复习总结", "Resumen de la ronda")),
                    )
                    .child(
                        div()
                            .px_3()
                            .py_1()
                            .rounded_full()
                            .bg(cx.theme().muted)
                            .text_xs()
                            .font_family("ui-monospace")
                            .child(format!("{} {elapsed}", ui.text("用时", "Tiempo"))),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{} {total} · {} {elapsed}",
                        ui.text("共复习", "Total"),
                        ui.text("用时", "Tiempo"),
                    )),
            )
            .child(grades)
            .child(weak_section)
            .child(actions)
            .into_any_element()
    }

    fn card_grade_row(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let mut buttons = div().flex().items_center().gap_2().flex_wrap();
        for (index, grade, label) in [
            (1, "again", ui.text("忘了", "Olvidé")),
            (2, "hard", ui.text("模糊", "Dudé")),
            (3, "good", ui.text("认识", "Sé")),
        ] {
            let preview = self.grade_preview_label(grade);
            buttons = buttons.child(
                self.button(
                    format!("grade-{grade}"),
                    format!("{index} {label} · {preview}"),
                    Action::Grade(grade.into()),
                    cx,
                )
                .outline()
                .tooltip(format!(
                    "{} {preview}",
                    ui.text("下次复习：", "Próximo repaso: ")
                )),
            );
        }
        div()
            .id("card-grade-row")
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .flex_wrap()
            .pt_3()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "回忆后评分 · 数字键 1 / 2 / 3",
                        "Califica tras recordar · teclas 1 / 2 / 3",
                    )),
            )
            .child(buttons)
            .into_any_element()
    }

    fn video_caption_body(
        &self,
        card: &Card,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let zh_first = self.card_play_mode.is_chinese_first();
        let has_zh = !card.back.trim().is_empty();
        if zh_first && !self.revealed && has_zh {
            return div()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .w_full()
                .whitespace_normal()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(card.back.trim().to_string()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(0xd5e0da))
                        .child(self.card_listen_prompt(!card.media.is_empty())),
                )
                .into_any_element();
        }
        let mut body = div().flex().flex_col().items_center().gap_1().w_full();
        if zh_first && self.revealed && has_zh {
            body = body.child(
                div()
                    .text_sm()
                    .whitespace_normal()
                    .text_color(rgb(0xd5e0da))
                    .child(card.back.trim().to_string()),
            );
        }
        body = body.child(
            div()
                .w_full()
                .flex()
                .justify_center()
                .font_weight(FontWeight::SEMIBOLD)
                .child(self.card_front_view(card, window, cx, true)),
        );
        if !zh_first && self.revealed && has_zh {
            body = body.child(
                div()
                    .text_sm()
                    .whitespace_normal()
                    .text_color(rgb(0xd5e0da))
                    .child(card.back.trim().to_string()),
            );
        }
        if zh_first && !has_zh && !self.revealed {
            body = body.child(div().text_xs().text_color(rgb(0xd5e0da)).child(ui.text(
                "此卡暂无中文释义，已直接展示原文",
                "Sin traducción al chino; se muestra el original",
            )));
        }
        body.into_any_element()
    }

    /// Request a scroll that brings the notes panel (or its bottom editor
    /// form) inside the page viewport. The request is applied once the panel
    /// has been laid out, so opening from the card never leaves the editor
    /// offscreen with no visible change.
    pub(crate) fn reveal_card_notes_panel(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
        align_bottom: bool,
    ) {
        self.clear_card_notes_scroll();
        self.card_notes.scroll_request = Some(align_bottom);
        cx.notify();
    }

    pub(crate) fn flush_card_notes_scroll(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.card_notes.scroll_request.is_none() {
            return false;
        }
        if !self.card_notes_panel_visible() {
            self.clear_card_notes_scroll();
            return false;
        }
        if !self.card_notes.scroll_armed {
            self.card_notes.scroll_armed = true;
            cx.on_next_frame(window, |this, window, cx| {
                if this.flush_card_notes_scroll(window, cx) {
                    cx.notify();
                }
            });
            return false;
        }
        let Some(panel) = *self.card_notes.panel_bounds.borrow() else {
            return false;
        };
        let Some(align_bottom) = self.card_notes.scroll_request.take() else {
            return false;
        };
        self.card_notes.scroll_armed = false;
        let viewport = self.page_scroll.bounds();
        if viewport.size.height <= px(0.) || panel.size.height <= px(0.) {
            return false;
        }
        let margin = px(16.);
        let visible_top = viewport.top() + margin;
        let visible_bottom = viewport.bottom() - margin;
        if panel.top() >= visible_top && panel.bottom() <= visible_bottom {
            return false;
        }
        let current = self.page_scroll.offset();
        let delta = if align_bottom {
            panel.bottom() - visible_bottom
        } else {
            panel.top() - visible_top
        };
        if delta.abs() < px(1.) {
            return false;
        }
        let max = self.page_scroll.max_offset();
        let y = (current.y - delta).clamp(-max.y.max(px(0.)), px(0.));
        if y == current.y {
            return false;
        }
        self.page_scroll.set_offset(point(current.x, y));
        true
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
                // The recap lives inside the flipping card face; editing notes
                // must not also collapse the answer.
                cx.stop_propagation();
                this.handle(Action::CardNoteEdit, window, cx);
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
                    .child({
                        let button = self
                            .button(
                                "card-notes-preview-edit",
                                self.ui_lang.text("编辑", "Editar"),
                                Action::CardNoteEdit,
                                cx,
                            )
                            .ghost()
                            .xsmall();
                        #[cfg(debug_assertions)]
                        let button = note_probe_wrap("preview-edit", button);
                        button
                    }),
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

    /// Card front rendered with native word-cell selection (`Surface::Card`)
    /// and inline amber underlines for stored phrase notes, so users can drag
    /// or double-click any word/phrase to annotate or ask AI directly. Audio
    /// cards make every plain word click-to-play at that subtitle position.
    fn card_front_view(
        &self,
        card: &Card,
        _window: &mut Window,
        cx: &mut Context<Self>,
        over_video: bool,
    ) -> AnyElement {
        let doc_key = format!("{}:{}", card.kind, card.id);
        self.subtitle_text.borrow_mut().card_document(
            clarora_gpui::subtitle_selection::Document::from_plain(doc_key, &card.front),
        );
        let words = self.subtitle_text.borrow().card_word_ranges();
        if words.is_empty() {
            let text = TextView::markdown("card-front", card.front.clone()).selectable(true);
            return if over_video {
                div()
                    .text_color(rgb(0xffffff))
                    .child(text)
                    .into_any_element()
            } else {
                text.into_any_element()
            };
        }
        let spans = if self.revealed && !self.card_blind_active_for(card) {
            clarora_gpui::annotations::quote_byte_spans(&card.front, &self.card_notes.annotations)
        } else {
            Vec::new()
        };
        let skill_ranges = if self.card_blind_active_for(card) {
            Vec::new()
        } else {
            self.skill_match_ranges(&card.front)
        };
        let accent = design::annotation_accent(cx);
        let skill_accent = design::skill_accent(cx);
        let audio_playback = !card.media.is_empty() && card.kind != "video";
        let play_tip = audio_playback.then(|| {
            self.ui_lang
                .text(
                    "点击从该词位置播放",
                    "Haz clic para reproducir desde esta palabra",
                )
                .to_string()
        });
        let mut line = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_start()
            .gap_x_1()
            .gap_y_1();
        for (word_index, word) in words.into_iter().enumerate() {
            let annotation = spans
                .iter()
                .find(|(range, _)| word.start < range.end && word.end > range.start)
                .and_then(|(_, index)| self.card_notes.annotations.get(*index));
            let annotation_id = annotation.map(|annotation| annotation.id.clone());
            let note = annotation
                .map(|annotation| annotation.note.trim().to_string())
                .filter(|note| !note.is_empty());
            let skill_matched = skill_ranges
                .iter()
                .any(|range| word.start < range.end && word.end > range.start);
            // Keep a transparent bottom border on plain words so every word
            // cell shares identical height and baseline with underlined words.
            let mut cell = div()
                .id(("card-front-word", word_index))
                .border_b_2()
                .border_color(gpui::transparent_black())
                .when(skill_matched, |cell| {
                    cell.underline()
                        .text_decoration_2()
                        .text_decoration_color(skill_accent)
                })
                .child(self.subtitle_fragment(
                    subtitle_text_ui::Surface::Card,
                    0,
                    Some(word_index),
                    cx,
                ));
            cell = if over_video {
                cell.text_color(rgb(0xffffff))
            } else {
                cell.text_color(cx.theme().foreground)
            };
            if let Some(id) = annotation_id {
                cell = cell
                    .border_color(accent)
                    .cursor_pointer()
                    .when_some(note, |cell, note| {
                        cell.tooltip(move |window, cx| Tooltip::new(note.clone()).build(window, cx))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        // Dragging across an underlined word to select a phrase
                        // must stay a text selection, not open the editor.
                        if this.subtitle_dragged() {
                            return;
                        }
                        cx.stop_propagation();
                        this.handle(Action::CardAnnotationEdit(id.clone()), window, cx);
                    }));
                line = line.child(cell);
            } else if skill_matched {
                cell = cell
                    .cursor_pointer()
                    .hover(move |style| style.bg(skill_accent.opacity(0.18)).rounded_sm());
                let popover_id = format!(
                    "card-skill-word-{}-{}-{word_index}",
                    if over_video { "v" } else { "c" },
                    card.id
                );
                line = line.child(self.learning_skill_word_popover(
                    popover_id,
                    &card.front,
                    word.clone(),
                    cell,
                    over_video || audio_playback,
                    cx,
                ));
            } else if audio_playback {
                cell = cell
                    .cursor_pointer()
                    .hover(|style| style.bg(cx.theme().accent).rounded_sm())
                    .when_some(play_tip.clone(), |cell, tip| {
                        cell.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    })
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        // Dragging to select text or double-clicking to select
                        // a word must stay a text gesture, not play the card.
                        if this.subtitle_dragged() {
                            return;
                        }
                        let ClickEvent::Mouse(click) = event else {
                            return;
                        };
                        if click.up.button != MouseButton::Left
                            || click.up.click_count != 1
                            || (click.up.position - click.down.position).magnitude() > 4.
                        {
                            return;
                        }
                        cx.stop_propagation();
                        this.handle(Action::CardPlayWord(word_index), window, cx);
                    }));
                line = line.child(cell);
            } else {
                line = line.child(cell);
            }
        }
        line.into_any_element()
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
                        "还没有短语批注。在卡片上划选或双击词句即可直接批注。",
                        "Aún no hay notas de expresiones. Selecciona o haz doble clic en una frase para anotar.",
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
                            .child({
                                let button = self
                                    .button(
                                        format!("card-annotation-edit-{}", annotation.id),
                                        ui.text("编辑", "Editar"),
                                        Action::CardAnnotationEdit(annotation.id.clone()),
                                        cx,
                                    )
                                    .ghost()
                                    .xsmall();
                                #[cfg(debug_assertions)]
                                let button = note_probe_wrap("annotation-edit", button);
                                button
                            })
                            .child({
                                let button = self
                                    .button(
                                        format!("card-annotation-delete-{}", annotation.id),
                                        ui.text("删除", "Eliminar"),
                                        Action::CardAnnotationDelete(annotation.id.clone()),
                                        cx,
                                    )
                                    .ghost()
                                    .xsmall();
                                #[cfg(debug_assertions)]
                                let button = note_probe_wrap("annotation-delete", button);
                                button
                            }),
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
        let bounds = self.card_notes.panel_bounds.clone();
        let panel = panel(cx)
            .id("card-notes-panel")
            .relative()
            .child(
                canvas(
                    |_, _, _| (),
                    move |area, _, _, _| {
                        *bounds.borrow_mut() = Some(area);
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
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
            .when_some(self.card_notes.linked_target.clone(), |panel, target| {
                use clarora_gpui::annotations::CardAnnotationTarget;
                let (label, plain_label) = match (&target, ui) {
                    (CardAnnotationTarget::LinkedMedia { target_kind, .. }, UiLang::Zh)
                        if target_kind == clarora_gpui::annotations::VIDEO =>
                    {
                        ("🔗 已与原视频联动 · 查看原文", "已与原视频联动")
                    }
                    (CardAnnotationTarget::LinkedMedia { .. }, UiLang::Zh) => {
                        ("🔗 已与原音频联动 · 查看原文", "已与原音频联动")
                    }
                    (CardAnnotationTarget::LinkedMedia { target_kind, .. }, UiLang::Es)
                        if target_kind == clarora_gpui::annotations::VIDEO =>
                    {
                        (
                            "🔗 Vinculada al vídeo original · Ver original",
                            "Vinculada al vídeo original",
                        )
                    }
                    (CardAnnotationTarget::LinkedMedia { .. }, UiLang::Es) => (
                        "🔗 Vinculada al audio original · Ver original",
                        "Vinculada al audio original",
                    ),
                    (CardAnnotationTarget::CardOnly { .. }, _) => return panel,
                };
                if self.card_context.source.is_none() {
                    return panel.child(
                        div()
                            .id("card-notes-linked")
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(accent)
                            .child(plain_label),
                    );
                }
                panel.child(
                    div()
                        .id("card-notes-linked")
                        .flex()
                        .items_center()
                        .gap_1()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(accent)
                        .hover(|style| style.opacity(0.75))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.handle(Action::JumpCardSource, window, cx);
                        }))
                        .child(label),
                )
            })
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
                    .child(div().w_full().child(
                        Textarea::new(self.inputs.textarea(crate::InputKey::CardNote)).h(px(88.)),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .child({
                                let button = self
                                    .button(
                                        "card-note-save",
                                        ui.text("保存笔记", "Guardar nota"),
                                        Action::CardNoteSave,
                                        cx,
                                    )
                                    .primary();
                                #[cfg(debug_assertions)]
                                let button = note_probe_wrap("note-save", button);
                                button
                            })
                            .when(!self.card_notes.note.trim().is_empty(), |row| {
                                row.child({
                                    let button = self
                                        .button(
                                            "card-note-delete",
                                            ui.text("删除笔记", "Eliminar nota"),
                                            Action::CardNoteDelete,
                                            cx,
                                        )
                                        .ghost();
                                    #[cfg(debug_assertions)]
                                    let button = note_probe_wrap("note-delete", button);
                                    button
                                })
                            })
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
                            .child({
                                let button = self
                                    .button(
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
                                    );
                                #[cfg(debug_assertions)]
                                let button = note_probe_wrap("annotation-add", button);
                                button
                            }),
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
                                .child(Textarea::new(
                                    self.inputs.textarea(crate::InputKey::CardAnnotationNote),
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .justify_end()
                                        .when_some(
                                            self.card_notes.editing_annotation.clone(),
                                            |row, id| {
                                                row.child({
                                                    let button = self
                                                        .button(
                                                            "card-annotation-form-delete",
                                                            ui.text("删除批注", "Eliminar nota"),
                                                            Action::CardAnnotationDelete(id),
                                                            cx,
                                                        )
                                                        .ghost()
                                                        .small();
                                                    #[cfg(debug_assertions)]
                                                    let button = note_probe_wrap(
                                                        "annotation-form-delete",
                                                        button,
                                                    );
                                                    button
                                                })
                                            },
                                        )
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
                                        .child({
                                            let button = self
                                                .button(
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
                                                );
                                            #[cfg(debug_assertions)]
                                            let button = note_probe_wrap("annotation-save", button);
                                            button
                                        }),
                                ),
                        )
                    }),
            );
        panel.into_any_element()
    }

    pub(crate) fn card_progress_for(
        &self,
        card: &Card,
    ) -> clarora_gpui::flashcard_play_mode::FlashcardProgress {
        self.card_playback
            .progress_for(&clarora_gpui::flashcard_play_mode::target_key(
                &card.kind, &card.id,
            ))
    }

    pub(crate) fn card_blind_active_for(&self, card: &Card) -> bool {
        self.card_progress_for(card)
            .blind_active(self.card_play_mode, !card.media.is_empty())
    }

    pub(crate) fn card_phase_for(
        &self,
        card: &Card,
    ) -> Option<clarora_gpui::flashcard_play_mode::FlashcardPhase> {
        self.card_progress_for(card)
            .phase(self.card_play_mode, !card.media.is_empty())
    }

    /// Text drawn over the video card's picture. Empty means no subtitle
    /// overlay should be mounted: hidden by the card preference, blind
    /// listening, or a card with no text to show.
    pub(crate) fn card_video_caption_text(&self, card: &Card) -> String {
        if !self.card_captions_enabled || self.card_blind_active_for(card) {
            return String::new();
        }
        let zh_first = self.card_play_mode.is_chinese_first();
        let has_zh = !card.back.trim().is_empty();
        if zh_first && !self.revealed && has_zh {
            format!(
                "{}\n{}",
                card.back.trim(),
                self.card_listen_prompt(!card.media.is_empty())
            )
        } else if zh_first && !has_zh && !card.front.trim().is_empty() {
            format!(
                "{}\n{}",
                card.front.trim(),
                self.ui_lang.text(
                    "此卡暂无中文释义，已直接展示原文",
                    "Sin traducción al chino; se muestra el original",
                )
            )
        } else if card.front.trim().is_empty() {
            String::new()
        } else if self.revealed && !card.back.trim().is_empty() {
            format!("{}\n{}", card.front.trim(), card.back.trim())
        } else {
            card.front.trim().to_string()
        }
    }

    fn card_phase_badge(
        &self,
        phase: clarora_gpui::flashcard_play_mode::FlashcardPhase,
        cx: &Context<Self>,
    ) -> AnyElement {
        use clarora_gpui::flashcard_play_mode::FlashcardPhase;
        let (label, current, total) = match phase {
            FlashcardPhase::Blind { current, total } => {
                (self.ui_lang.text("盲听", "A ciegas"), current, total)
            }
            FlashcardPhase::Reveal { current, total } => {
                (self.ui_lang.text("显字", "Con texto"), current, total)
            }
        };
        div()
            .rounded_full()
            .px_2p5()
            .py_1()
            .text_xs()
            .font_family("ui-monospace")
            .bg(cx.theme().accent)
            .text_color(cx.theme().primary)
            .child(format!("{label} {current}/{total}"))
            .into_any_element()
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
            || !matches!(
                event.keystroke.key.as_str(),
                "space" | "enter" | "r" | "escape" | "left" | "right"
            )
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
                || contexts.iter().any(|c| c.contains("StudyCard"))
                || (matches!(self.page.as_str(), "flashcard" | "discover")
                    && contexts.iter().any(|c| c.contains("SubtitleText"))))
        {
            return false;
        }
        // A held key must not flood flips/playback. Empty/loading cards never act
        // on a previous card's media or acquire a hidden back face.
        if !event.is_held {
            match event.keystroke.key.as_str() {
                "escape" => {
                    if self.card_notes.open {
                        self.handle(Action::CardNoteToggle, window, cx);
                        return true;
                    }
                    if self.review_session.summary_open {
                        self.handle(Action::CloseReviewSummary, window, cx);
                        return true;
                    }
                    if self.revealed {
                        self.handle(Action::Flip, window, cx);
                        return true;
                    }
                    return false;
                }
                "left" | "right" if self.cards_ready() && !self.cards.is_empty() => {
                    let action = if event.keystroke.key == "left" {
                        Action::Previous
                    } else {
                        Action::Next
                    };
                    self.handle(action, window, cx);
                    return true;
                }
                "r" if self.cards_ready() && self.current_card().is_some() => {
                    self.handle(Action::ReplayCard, window, cx);
                    return true;
                }
                _ => {}
            }
            if self.cards_ready()
                && let Some(card) = self.current_card()
            {
                let action = match event.keystroke.key.as_str() {
                    // Space is the global play/pause/replay key; text-only cards
                    // degrade to flipping because they have no audio to control.
                    "space" if card.media.is_empty() => Action::Flip,
                    "space" => Action::Play,
                    // Enter always reveals answers; during blind listening it only
                    // lifts the mask first so the back remains a manual choice.
                    "enter" if self.card_blind_active_for(&card) => Action::CardRevealText,
                    "enter" => Action::Flip,
                    _ => return false,
                };
                self.handle(action, window, cx);
            }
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

    fn card_delete_confirm_panel(&self, card: &Card, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        panel(cx)
            .id("card-delete-confirm")
            .border_color(cx.theme().danger.opacity(0.5))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().danger)
                    .child(ui.text("删除这张闪卡？", "¿Eliminar esta tarjeta?")),
            )
            .child(
                div()
                    .text_sm()
                    .whitespace_normal()
                    .text_color(cx.theme().foreground)
                    .child(card.front.trim().to_string()),
            )
            .child(
                div()
                    .text_xs()
                    .whitespace_normal()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "将同时删除闪卡与复习进度、取消收藏并移除音视频片段标记；源音频/视频中的批注将保留",
                        "Se eliminarán la tarjeta, el progreso y la marca del clip; las notas del audio/vídeo original se conservan.",
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .when(self.card_context.source.is_some(), |row| {
                        row.child(
                            self.button(
                                "card-delete-jump",
                                ui.text("跳转原文确认", "Ver original"),
                                Action::JumpCardSource,
                                cx,
                            )
                            .outline(),
                        )
                    })
                    .child(
                        self.button(
                            "card-delete-cancel",
                            ui.text("取消", "Cancelar"),
                            Action::CardDeleteCancel,
                            cx,
                        )
                        .outline(),
                    )
                    .child(
                        self.button(
                            "card-delete-confirm",
                            ui.text("确认删除", "Eliminar"),
                            Action::CardDeleteConfirm,
                            cx,
                        )
                        .danger(),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn saved_cards_view(
        &self,
        _window: &mut Window,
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
                    )
                    .selectable(true),
                );
            if !card.back.trim().is_empty() {
                item = item.child(
                    TextView::markdown(
                        SharedString::from(format!("saved-card-back-{index}")),
                        card.back.clone(),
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
        let ui = self.ui_lang;
        let summary_open = !discover && self.due && self.review_session.summary_open;
        let compact_window = f32::from(window.viewport_size().height) < 760.
            || f32::from(window.viewport_size().width) < 760.;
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
        if !discover
            && self.due
            && !summary_open
            && (!self.cards.is_empty()
                || self.review_session.total() > 0
                || self.review_session.started.is_some())
        {
            content = content.child(self.review_session_bar(cx));
        }
        if !summary_open {
            let favorite = self
                .current_card()
                .is_some_and(|card| self.is_favorite_card(&card));
            let favorite_label = if favorite {
                format!("★ {}", ui.text("已收藏", "Favorito"))
            } else {
                format!("☆ {}", ui.text("收藏", "Favorito"))
            };
            let free_browse_revealed = !self.due && self.revealed && !self.cards.is_empty();
            let next_button = self
                .button("next", ui.text("下一张 →", "Siguiente →"), Action::Next, cx)
                .disabled(self.cards.is_empty());
            let next_button = if free_browse_revealed {
                next_button.primary().tooltip(ui.text(
                    "已看到答案，前往下一张",
                    "Respuesta visible; pasa a la siguiente",
                ))
            } else {
                next_button
            };
            content = content.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        self.button(
                            "previous",
                            ui.text("← 上一张", "← Anterior"),
                            Action::Previous,
                            cx,
                        )
                        .disabled(self.cards.is_empty()),
                    )
                    .child(next_button)
                    .child(
                        self.button(
                            "review-loop",
                            if self.review_loop {
                                ui.text("循环复习 ✓", "Bucle ✓")
                            } else {
                                ui.text("循环复习", "Bucle")
                            },
                            Action::ReviewLoop(!self.review_loop),
                            cx,
                        )
                        .outline()
                        .selected(self.review_loop)
                        .tooltip(ui.text(
                            "开启后最后一张的下一张会回到第一张；关闭则停在最后一张",
                            "Al activarlo, después de la última vuelve a la primera",
                        )),
                    )
                    .child(
                        self.button("favorite", favorite_label, Action::Favorite, cx)
                            .outline()
                            .selected(favorite)
                            .disabled(self.current_card().is_none())
                            .tooltip(if favorite {
                                ui.text("取消收藏当前卡片", "Quitar de favoritos")
                            } else {
                                ui.text("收藏当前卡片", "Añadir a favoritos")
                            }),
                    )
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
        }
        if discover {
            content = content.child(
                div()
                    .flex()
                    .gap_2()
                    .child(self.button("discover-all", "全部内容", Action::Saved(false), cx))
                    .child(self.button("discover-saved", "我的收藏", Action::Saved(true), cx)),
            );
        }
        if !discover
            && !summary_open
            && self.card_delete_confirm
            && let Some(card) = self.current_card()
        {
            content = content.child(self.card_delete_confirm_panel(&card, cx));
        }
        if let Some(undo) = self.review_undo_banner(cx) {
            content = content.child(undo);
        }
        if summary_open {
            content = content.child(self.review_summary_panel(cx));
        } else if let Some(card) = self.current_card() {
            let has_audio = !card.media.is_empty();
            let blind = self.card_blind_active_for(&card);
            let phase = self.card_phase_for(&card);
            let zh_first = self.card_play_mode.is_chinese_first();
            let has_zh = !card.back.trim().is_empty();
            let zh_front_active = zh_first && !self.revealed && has_zh;
            let back = if blind {
                self.ui_lang
                    .text(
                        "先盲听音频，再核对文字。",
                        "Escucha el audio y luego comprueba el texto.",
                    )
                    .into()
            } else if self.revealed {
                if card.back.trim().is_empty() {
                    "暂无翻译 · 点击「编辑此卡」可随时补充".into()
                } else {
                    card.back.clone()
                }
            } else {
                "按回车键翻面查看释义".into()
            };
            // Notes stay hidden before the answer is revealed, then appear as a
            // quiet recap that never pushes the card content aside.
            let notes_preview = (self.revealed && !self.card_notes.open && !blind)
                .then(|| self.card_notes_preview(cx))
                .flatten();
            let is_video_card = card.kind == "video" && !card.media.is_empty();
            let is_media_card = !card.media.is_empty();
            let video_height = self.card_video_picture_height(window);
            let video_caption = self.card_video_caption_text(&card);
            let video_caption_active =
                is_video_card && !self.card_video_hidden && !video_caption.is_empty();
            if is_video_card {
                let mask_height = (video_height * 0.24).clamp(44., 104.);
                let mask_active = self.card_video_mask_subtitles || blind;
                let mut video_card = div()
                    .w_full()
                    .rounded_2xl()
                    .overflow_hidden()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .shadow_sm()
                    .flex()
                    .flex_col();
                if self.card_video_hidden {
                    video_card = video_card.child(
                        div()
                            .id("card-video-hidden-placeholder")
                            .w_full()
                            .px_4()
                            .py_3()
                            .bg(cx.theme().muted)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(ui.text(
                                        "视频画面已隐藏，仅保留声音与字幕控制",
                                        "Vídeo oculto; solo audio y subtítulos",
                                    )),
                            ),
                    );
                } else {
                    let picture = div()
                        .id("card-video-picture")
                        .relative()
                        .w_full()
                        .h(px(video_height))
                        .overflow_hidden()
                        .cursor_pointer()
                        .bg(rgb(0x090e0c))
                        .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                            if !event.standard_click()
                                || window.has_active_dialog(cx)
                                || this.subtitle_dragged()
                            {
                                return;
                            }
                            this.handle(Action::Play, window, cx);
                        }))
                        .child(self.video_viewport_probe(cx))
                        .when(
                            self.media.snapshot.frame.is_some()
                                && self.media.snapshot.path == card.media,
                            |view| view.child(self.video_frame_surface.clone()),
                        )
                        .when(mask_active, |view| {
                            view.child(
                                div()
                                    .id("card-video-mask")
                                    .absolute()
                                    .bottom_0()
                                    .left_0()
                                    .right_0()
                                    .h(px(mask_height))
                                    .bg(rgba(0x050a08f5)),
                            )
                        })
                        .when(video_caption_active, |view| {
                            let caption_size = f32::from(self.video.subtitle_size);
                            let caption_line = (caption_size * 1.4).round();
                            let caption_max = caption_line * 4. + 24.;
                            let caption = div()
                                .id("card-video-caption")
                                .absolute()
                                .bottom_2()
                                .left_2()
                                .right_2()
                                .px_4()
                                .py_2()
                                .rounded_lg()
                                .max_h(px(caption_max))
                                .overflow_y_scroll()
                                .bg(rgba(0x050a08d9))
                                .text_color(rgb(0xffffff))
                                .text_size(px(caption_size))
                                .line_height(px(caption_line))
                                .text_center()
                                .child(self.video_caption_body(&card, window, cx));
                            #[cfg(debug_assertions)]
                            let caption = caption.children(ui_smoke_probe::caption_probe());
                            view.child(caption)
                        });
                    video_card = video_card.child(picture);
                }
                video_card = video_card.child(div().p_2().child(self.transport(cx)));
                content = content.child(video_card);
            }
            content = content.child(
                div()
                    .id("study-card")
                    .key_context("StudyCard")
                    .when(is_media_card || compact_window, |view| view.p_5().gap_3())
                    .when(!is_media_card && !compact_window, |view| {
                        view.p_8().min_h(px(310.)).gap_6()
                    })
                    .when(video_caption_active, |view| view.p_4().gap_2())
                    .rounded_2xl()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .shadow_sm()
                    .flex()
                    .flex_col()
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
                                            .when(zh_first, |row| {
                                                row.child(
                                                    div()
                                                        .px_2()
                                                        .py_0p5()
                                                        .rounded_full()
                                                        .border_1()
                                                        .border_color(cx.theme().border)
                                                        .text_xs()
                                                        .font_family("ui-monospace")
                                                        .text_color(
                                                            cx.theme().muted_foreground,
                                                        )
                                                        .child(
                                                            self.ui_lang.text("中 → 英", "ZH → EN"),
                                                        ),
                                                )
                                            })
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!(
                                                "{:02}  /  {:02}",
                                                self.index + 1,
                                                self.cards.len()
                                            )),
                                    )
                                    .when(!discover, |row| {
                                        let suspended = self.card_context.suspended;
                                        let mut options = vec![
                                            ("编辑此卡".to_string(), Action::EditCard, false, false),
                                            (
                                                if suspended {
                                                    "恢复此卡复习"
                                                } else {
                                                    "暂停此卡复习"
                                                }
                                                .to_string(),
                                                Action::Suspend(!suspended),
                                                false,
                                                false,
                                            ),
                                        ];
                                        if self.card_context.source.is_some() {
                                            options.push((
                                                "跳转原文".to_string(),
                                                Action::JumpCardSource,
                                                false,
                                                false,
                                            ));
                                        }
                                        options.push((
                                            "删除此卡…".to_string(),
                                            Action::CardDeletePrompt,
                                            false,
                                            false,
                                        ));
                                        row.child(self.surface_menu(
                                            "card-more-menu",
                                            "更多 ▾".to_string(),
                                            options,
                                            cx,
                                        ))
                                    }),
                            ),
                    )
                    .child({
                        let front = if blind {
                            div()
                                .relative()
                                .py_4()
                                .w_full()
                                .flex()
                                .flex_col()
                                .items_center()
                                .text_center()
                                .gap_3()
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(self.ui_lang.text(
                                            "先听声音，再核对文字。",
                                            "Escucha primero y luego comprueba el texto.",
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .gap_2()
                                        .flex_wrap()
                                        .when_some(phase, |row, phase| {
                                            row.child(self.card_phase_badge(phase, cx))
                                        })
                                        .child(
                                            self.button(
                                                "card-reveal-text",
                                                self.ui_lang.text(
                                                    "提前显示文字（回车）",
                                                    "Mostrar texto (Intro)",
                                                ),
                                                Action::CardRevealText,
                                                cx,
                                            )
                                            .outline()
                                            .small(),
                                        ),
                                )
                        } else if zh_front_active {
                            // Active recall: show only the centered Chinese
                            // meaning and a quiet recall/listen prompt; keep
                            // English, annotations and skill hints hidden.
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .text_center()
                                .gap_3()
                                .child(
                                    div()
                                        .relative()
                                        .w_full()
                                        .when(is_video_card, |view| view.py_1())
                                        .when(!is_video_card, |view| view.py_4())
                                        .text_size(px(if card.kind == "word" {
                                            36.
                                        } else if is_video_card {
                                            20.
                                        } else {
                                            23.
                                        }))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .whitespace_normal()
                                        .child(card.back.trim().to_string()),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(self.card_listen_prompt(has_audio)),
                                )
                        } else if zh_first && self.revealed && has_zh {
                            // Revealed Chinese-first card: muted Chinese at top,
                            // prominent English below with full annotations/selection.
                            let mut face = div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap_3()
                                .child(
                                    div()
                                        .w_full()
                                        .text_center()
                                        .text_sm()
                                        .whitespace_normal()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(card.back.trim().to_string()),
                                )
                                .child(
                                    div()
                                        .relative()
                                        .when(is_video_card, |view| view.py_1())
                                        .when(!is_video_card, |view| view.py_4())
                                        .text_size(px(if card.kind == "word" {
                                            36.
                                        } else if is_video_card {
                                            20.
                                        } else {
                                            23.
                                        }))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(self.card_front_view(&card, window, cx, false)),
                                );
                            if !card.front.trim().is_empty()
                                && let Some(hint) = self.learning_skill_hint(
                                    &format!("card-{}", card.id),
                                    &card.front,
                                    cx,
                                )
                            {
                                face = face.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .flex_wrap()
                                        .child(hint),
                                );
                            }
                            face
                        } else {
                            let mut face = div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .relative()
                                        .when(is_video_card, |view| view.py_1())
                                        .when(!is_video_card, |view| view.py_4())
                                        .text_size(px(if card.kind == "word" {
                                            36.
                                        } else if is_video_card {
                                            20.
                                        } else {
                                            23.
                                        }))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(self.card_front_view(&card, window, cx, false)),
                                );
                            if !card.front.trim().is_empty()
                                && let Some(hint) = self.learning_skill_hint(
                                    &format!("card-{}", card.id),
                                    &card.front,
                                    cx,
                                )
                            {
                                face = face.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .flex_wrap()
                                        .child(hint),
                                );
                            }
                            if zh_first && !has_zh {
                                face = face.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(self.ui_lang.text(
                                            "此卡暂无中文释义，已直接展示原文",
                                            "Sin traducción al chino; se muestra el original",
                                        )),
                                );
                            }
                            face
                        };
                        #[cfg(debug_assertions)]
                        let front = if blind {
                            front
                        } else {
                            front.children(flashcard_shortcut_probe::front_probe())
                        };
                        div()
                            .id("card-face")
                            .flex()
                            .flex_col()
                            .gap_6()
                            .when(video_caption_active, |face| face.gap_3())
                            .cursor_pointer()
                            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                                if window.has_active_dialog(cx)
                                    || window.context_stack().iter().any(|context| {
                                        context.contains("Input")
                                            || context.contains("PopupMenu")
                                    })
                                {
                                    return;
                                }
                                let ClickEvent::Mouse(click) = event else {
                                    return;
                                };
                                // Dragging to select card text or double-clicking a
                                // word must stay a text gesture, not a flip.
                                if click.up.button != MouseButton::Left
                                    || click.up.click_count != 1
                                    || (click.up.position - click.down.position).magnitude() > 4.
                                    || this.subtitle_dragged()
                                {
                                    return;
                                }
                                let blind = this
                                    .current_card()
                                    .is_some_and(|card| this.card_blind_active_for(&card));
                                if blind {
                                    this.handle(Action::CardRevealText, window, cx);
                                } else {
                                    this.handle(Action::Flip, window, cx);
                                }
                            }))
                            .when(!blind, |face| {
                                face.when_some(phase, |face, phase| {
                                    face.child(div().flex().items_center().gap_2().child(
                                        self.card_phase_badge(phase, cx),
                                    ))
                                })
                            })
                            .when(!video_caption_active, |face| face.child(front))
                            .when(!(zh_first && has_zh) && !video_caption_active, |face| {
                                face.child(
                                    div().text_color(cx.theme().muted_foreground).child(
                                        TextView::markdown("card-back", back)
                                            .selectable(true),
                                    ),
                                )
                            })
                    })
                    .when_some(notes_preview, |card_view, preview| {
                        card_view.child(preview)
                    })
                    .when(!discover && self.due && self.revealed, |card_view| {
                        card_view.child(self.card_grade_row(cx))
                    })
                    .child(
                        div()
                            .mt_4()
                            .pt_5()
                            .when(video_caption_active, |footer| footer.mt_2().pt_3())
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .flex()
                            .justify_between()
                            .items_center()
                            .gap_3()
                            .flex_wrap()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if blind {
                                        ui.text("回车键：提前显示文字", "Intro: mostrar texto")
                                    } else if self.revealed {
                                        ui.text("回车键：收起答案", "Intro: ocultar respuesta")
                                    } else {
                                        ui.text("回车键：查看答案", "Intro: ver respuesta")
                                    })
                                    .when(has_audio && zh_front_active, |hint| {
                                        hint.child(ui.text(
                                            "空格键：听发音",
                                            "Espacio: escuchar",
                                        ))
                                    })
                                    .when(has_audio && !zh_front_active, |hint| {
                                        hint.child(if blind {
                                            ui.text(
                                                "空格键：播放 / 暂停 / 播完重播",
                                                "Espacio: reproducir / pausar",
                                            )
                                        } else {
                                            ui.text(
                                                "空格键：播放 / 暂停（听发音）",
                                                "Espacio: reproducir / pausar",
                                            )
                                        })
                                    })
                                    .when(!has_audio, |hint| {
                                        hint.child(ui.text("空格键：翻面", "Espacio: girar"))
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .flex_wrap()
                                    .child({
                                        let quote_text = self.card_quote_text(&card);
                                        self.button(
                                            "card-ask-ai",
                                            "✦ 问 AI",
                                            Action::AssistantQuote(
                                                clarora_gpui::assistant::Reference {
                                                    text: quote_text.clone(),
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
                                        .disabled(quote_text.trim().is_empty())
                                        .tooltip(self.card_quote_tooltip(&card))
                                    })
                                    .when(self.card_notes_entry_visible(), |row| {
                                        row.child(self.card_notes_toggle_button(cx))
                                    })
                                    .child(if blind {
                                        self.button(
                                            "card-reveal-footer",
                                            ui.text("提前显示文字", "Mostrar texto"),
                                            Action::CardRevealText,
                                            cx,
                                        )
                                        .primary()
                                        .tooltip(ui.text(
                                            "回车键：提前显示文字",
                                            "Intro: mostrar texto",
                                        ))
                                    } else {
                                        let button = self.button(
                                            "flip",
                                            if self.revealed {
                                                ui.text("收起答案", "Ocultar respuesta")
                                            } else {
                                                ui.text("查看答案", "Ver respuesta")
                                            },
                                            Action::Flip,
                                            cx,
                                        );
                                        if self.revealed {
                                            button.outline()
                                        } else {
                                            button.primary()
                                        }
                                        .tooltip(ui.text(
                                            "回车键：查看或收起答案",
                                            "Intro: ver u ocultar la respuesta",
                                        ))
                                    }),
                            ),
                    ),
            );
            if self.card_notes_panel_visible() {
                content = content.child(self.card_notes_panel(cx));
            }
            if !card.media.is_empty() && !is_video_card {
                content = content.child(self.transport(cx));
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
        content
    }
}
