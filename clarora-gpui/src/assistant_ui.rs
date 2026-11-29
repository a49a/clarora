//! App-wide sidecar: explicit references, readable transcript and a fixed composer.
use super::*;
use clarora_gpui::assistant::{self, ColumnWidth, Reference, ReferenceKind};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SelectionSource {
    #[default]
    Other,
    Transcript,
    Assistant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mount {
    Column,
    Page,
}

#[derive(Default)]
pub(super) struct State {
    #[cfg(debug_assertions)]
    pub debug_history_builds: std::rc::Rc<std::cell::Cell<u64>>,
    pub enabled: bool,
    pub legacy: bool,
    pub references: Vec<Reference>,
    pub pending: Option<(String, Vec<Reference>)>,
    pub draft_initialized: bool,
    pub error: String,
    pub failed_output: String,
    pub expanded: bool,
    pub expanded_turn: Option<usize>,
    pub sessions_open: bool,
    pub width_mode: ColumnWidth,
    pub scroll: ScrollHandle,
    pub(super) history_view: Option<Entity<super::assistant_history_ui::HistoryView>>,
    pub press: Option<Point<Pixels>>,
    /// Last mouse-down position, used when a keyboard shortcut quotes the
    /// currently focused selection after the press has been released.
    pub last_press: Option<Point<Pixels>>,
    pub last_source: SelectionSource,
    pub dragging: bool,
    pub offer: Option<(Reference, Point<Pixels>)>,
    /// English transcript frozen when the quote overlay was created.
    pub offer_transcript: Option<String>,
    pub return_focus: Option<FocusHandle>,
}
impl AppView {
    // Synchronize at action/tick boundaries, before drawing. Notifying a cached
    // child from inside parent Render can leave it stale until another event.
    pub(super) fn sync_assistant_history(&self, cx: &mut Context<Self>) {
        if let Some(view) = &self.assistant.history_view {
            view.update(cx, |history, cx| history.sync(self, cx));
        }
    }
    /// Keep assistant actions visibly distinct from selectable learning text.
    fn assistant_button(
        &self,
        key: impl Into<SharedString>,
        label: impl Into<SharedString>,
        action: Action,
        cx: &Context<Self>,
    ) -> Button {
        let icon = match &action {
            Action::AssistantSessions => Some("history"),
            Action::ChatSession(id) if id.is_empty() => Some("plus"),
            Action::AssistantWide => Some(match self.assistant.width_mode {
                ColumnWidth::Wide => "fullscreen-exit",
                ColumnWidth::Default => "fullscreen",
            }),
            Action::Assistant => Some("assistant-close"),
            Action::AssistantCurrent => Some("plus"),
            Action::AssistantRemove(_) => Some("close"),
            Action::AssistantCopy(_) | Action::CopySelection(_) => Some("copy"),
            Action::SaveAnswer => Some("bookmark"),
            Action::Chat => Some("send"),
            Action::Cancel => Some("close"),
            Action::AssistantReferenceDetails => Some(if self.assistant.expanded {
                "chevron-up"
            } else {
                "chevron-down"
            }),
            _ => None,
        };
        let selected = match &action {
            Action::AssistantSessions => self.assistant.sessions_open,
            Action::ChatSession(id) => !id.is_empty() && *id == self.chat.id,
            _ => false,
        };
        self.button(key, label, action, cx)
            .with_size(gpui_component::Size::Medium)
            .px_3()
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(cx.theme().muted)
                    .foreground(cx.theme().foreground)
                    .border(cx.theme().primary.opacity(0.3))
                    .hover(cx.theme().accent)
                    .active(cx.theme().primary.opacity(0.2)),
            )
            // Preserve the button shape even when its action is disabled.
            .border_color(cx.theme().primary.opacity(0.3))
            .selected(selected)
            .when_some(icon, |button, icon| {
                button.icon(Icon::default().path(format!("ui/{icon}.svg")))
            })
    }
    pub(super) fn persist_assistant_references(&self) -> Result<()> {
        self.lib.set_setting(
            "assistant_reference_draft",
            &serde_json::to_string(&self.assistant.references)?,
        )?;
        self.lib.set_setting(
            "assistant_draft_initialized",
            if self.assistant.draft_initialized {
                "true"
            } else {
                "false"
            },
        )
    }
    pub(super) fn open_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.assistant_open {
            self.assistant.return_focus = window.focused(cx);
        }
        self.assistant.enabled = true;
        self.assistant_open = true;
        if let Err(error) = self.lib.set_setting("assistant_open", "true") {
            self.report_status(FeedbackKind::Error, format!("助手状态保存失败：{error:#}"));
        }
        self.sync_chat(window, cx);
    }
    /// Attach the current material as the single full-text background. It is
    /// local-only until the user sends; blind modes keep their hidden text out.
    pub(super) fn attach_current_background(&mut self, cx: &App) -> Result<()> {
        self.attach_current_background_with(cx, false, true)
    }

    /// Blind listening exposes exactly the sentence the user explicitly
    /// revealed. Never attach the hidden full transcript or fall back to the
    /// active playback line, which may not have been revealed.
    pub(super) fn attach_blind_revealed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let text = self
            .audio
            .blind
            .revealed
            .as_ref()
            .map(|_| self.audio.blind.reference_for(self.audio.blind_chinese))
            .unwrap_or_default();
        ensure!(
            !text.trim().is_empty(),
            "盲听时请先点「看刚才一句」，再引用原文"
        );
        let (source, revision) = self
            .subtitle_source_with(true)
            .map(|(source, revision)| (Some(source), Some(revision)))
            .unwrap_or((None, None));
        self.add_assistant_references(
            Reference {
                text,
                kind: ReferenceKind::SelectedSubtitle,
                source: source.clone(),
                revision: revision.clone(),
            },
            None,
            source,
            revision,
            window,
            cx,
        )
    }

    fn attach_current_background_with(
        &mut self,
        cx: &App,
        include_hidden: bool,
        expand: bool,
    ) -> Result<()> {
        let text = self.current_material_text(cx, include_hidden);
        if text.trim().is_empty() {
            return Ok(());
        }
        let (source, revision) = self
            .subtitle_source_with(include_hidden)
            .map(|(source, revision)| (Some(source), Some(revision)))
            .unwrap_or((None, None));
        let next = match assistant::with_transcript_background(
            self.assistant.references.clone(),
            text.clone(),
            source.as_deref(),
            revision.as_deref(),
        ) {
            Ok(next) => next,
            Err(error) => {
                // Long books/transcripts can exceed the reference budget. Keep
                // the assistant useful by falling back to the current sentence
                // or page instead of failing the whole attachment.
                let fallback = self.current_material_excerpt(cx, include_hidden);
                if fallback.trim().is_empty() || fallback == text {
                    return Err(error);
                }
                let next = assistant::with_transcript_background(
                    self.assistant.references.clone(),
                    fallback,
                    source.as_deref(),
                    revision.as_deref(),
                )?;
                self.report_status(
                    FeedbackKind::Info,
                    "当前材料过长，已改为引用当前句或当前页".into(),
                );
                next
            }
        };
        if next != self.assistant.references {
            self.assistant.references = next;
            self.assistant.draft_initialized = true;
            self.persist_assistant_references()?;
            self.assistant.expanded = expand;
            self.assistant.error.clear();
        }
        Ok(())
    }

    pub(super) fn subtitle_source(&self) -> Option<(String, String)> {
        self.subtitle_source_with(false)
    }

    fn subtitle_source_with(&self, include_hidden: bool) -> Option<(String, String)> {
        let cues = match self.page.as_str() {
            "video" => &self.video.cues,
            "listening" if include_hidden || !self.audio.blind.enabled => &self.audio.cues,
            _ => return None,
        };
        if cues.is_empty() {
            return None;
        }
        let revision = clarora_gpui::assistant::subtitle_revision(cues);
        let source = if self.page == "video" {
            self.video
                .collection
                .active()
                .map(|video| {
                    let part = video
                        .series
                        .as_ref()
                        .and_then(|series| series.current)
                        .map_or(0, |index| index + 1);
                    format!("video:{}:{part}", video.id)
                })
                .unwrap_or_else(|| {
                    format!(
                        "video-file:{}",
                        self.video
                            .path
                            .as_ref()
                            .map(|path| path.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    )
                })
        } else {
            format!("audio:{}", self.audio.current_id)
        };
        Some((source, revision))
    }
    pub(super) fn add_material_background(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let (source, revision) = self.subtitle_source().unzip();
        self.add_assistant_reference(
            Reference {
                text,
                kind: ReferenceKind::TranscriptBackground,
                source,
                revision,
            },
            window,
            cx,
        )
    }

    /// Free-form questions typed in the video AI panel must carry the same
    /// subtitle material as the explicit "ask current/full transcript" actions.
    /// Without this, `Command::Chat` sends only the user's typed question (or an
    /// unrelated selection), so the model has no video context.
    pub(super) fn ensure_video_question_context(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if self.page != "video" || self.video.cues.is_empty() {
            return Ok(());
        }
        let Some((source, revision)) = self.subtitle_source() else {
            return Ok(());
        };
        if self.assistant.references.iter().any(|reference| {
            reference.kind == ReferenceKind::TranscriptBackground
                && reference.source.as_deref() == Some(source.as_str())
        }) {
            return Ok(());
        }
        let transcript = if self.video.transcript.text.trim().is_empty() {
            self.video
                .cues
                .iter()
                .map(|cue| cue.text.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            self.video.transcript.text.clone()
        };
        if transcript.trim().is_empty() {
            return Ok(());
        }
        self.add_assistant_reference(
            Reference {
                text: transcript,
                kind: ReferenceKind::TranscriptBackground,
                source: Some(source),
                revision: Some(revision),
            },
            window,
            cx,
        )
    }

    fn current_material_excerpt(&self, cx: &App, include_hidden: bool) -> String {
        match self.page.as_str() {
            "listening" | "video" => {
                let cues = if self.page == "listening" {
                    &self.audio.cues
                } else {
                    &self.video.cues
                };
                if self.page == "listening" && self.audio.blind.enabled && !include_hidden {
                    return String::new();
                }
                clarora_gpui::video_subtitles::active(cues, self.media.snapshot.position)
                    .and_then(|index| cues.get(index))
                    .map(|cue| cue.text.clone())
                    .unwrap_or_default()
            }
            _ => self.reference(cx),
        }
    }

    fn current_material_text(&self, cx: &App, include_hidden: bool) -> String {
        match self.page.as_str() {
            "listening" if include_hidden || !self.audio.blind.enabled => self
                .audio
                .cues
                .iter()
                .map(|cue| cue.text.as_str())
                .collect::<Vec<_>>()
                .join(
                    "
",
                ),
            "video" if !self.video_repeat_blind() && !self.video.cues.is_empty() => self
                .video
                .cues
                .iter()
                .map(|cue| cue.text.as_str())
                .collect::<Vec<_>>()
                .join(
                    "
",
                ),
            "speaking" => {
                let question = self.value("reference", cx);
                let draft = self.value("speaking_answer_draft", cx);
                if question.trim().is_empty() && draft.trim().is_empty() {
                    String::new()
                } else {
                    format!(
                        "题目：
{question}

我的作答：
{draft}"
                    )
                }
            }
            "listening" | "video" => String::new(),
            _ => self.reference(cx),
        }
    }

    pub(super) fn add_assistant_reference(
        &mut self,
        reference: Reference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.add_assistant_references(reference, None, None, None, window, cx)
    }
    pub(super) fn add_subtitle_question(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let cues = match self.page.as_str() {
            "video" => &self.video.cues,
            "listening" if !self.audio.blind.enabled => &self.audio.cues,
            _ => anyhow::bail!("请在音视频字幕中选择要提问的文字"),
        };
        let transcript = cues
            .iter()
            .map(|cue| cue.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        self.add_subtitle_question_with(text, Some(transcript), window, cx)
    }

    /// Quote a selection from the English transcript view. The full background
    /// is the deduplicated English paragraphs, not the bilingual cue text.
    pub(super) fn add_transcript_question(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            !self.video.transcript.text.trim().is_empty(),
            "当前没有可引用的全文"
        );
        self.add_subtitle_question_with(text, Some(self.video.transcript.text.clone()), window, cx)
    }

    pub(super) fn add_transcript_question_frozen(
        &mut self,
        text: String,
        transcript: Option<String>,
        source: Option<String>,
        revision: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let transcript = transcript
            .or_else(|| {
                (!self.video.transcript.text.is_empty()).then(|| self.video.transcript.text.clone())
            })
            .context("没有可引用的英文全文")?;
        self.add_assistant_references(
            Reference {
                text,
                kind: ReferenceKind::SelectedSubtitle,
                source: source.clone(),
                revision: revision.clone(),
            },
            Some(transcript),
            source,
            revision,
            window,
            cx,
        )
    }

    fn add_subtitle_question_with(
        &mut self,
        text: String,
        transcript: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let (source, revision) = self
            .subtitle_source()
            .map(|(source, revision)| (Some(source), Some(revision)))
            .unwrap_or((None, None));
        self.add_assistant_references(
            Reference {
                text,
                kind: ReferenceKind::SelectedSubtitle,
                source: source.clone(),
                revision: revision.clone(),
            },
            transcript,
            source,
            revision,
            window,
            cx,
        )
    }
    fn add_assistant_references(
        &mut self,
        reference: Reference,
        transcript: Option<String>,
        source: Option<String>,
        revision: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(!reference.text.trim().is_empty(), "请先用鼠标选取文字");
        let selected_text = reference.text.clone();
        let mut next = self.assistant.references.clone();
        if !next.contains(&reference) {
            next.push(reference);
        }
        assistant::validate(&next)?;
        let mut notice = None;
        if let Some(text) = transcript {
            if text.trim().is_empty() {
                notice = Some("已添加选中字幕。生成或导入完整字幕后可附上全文背景。".into());
            } else {
                let background = Reference {
                    text,
                    kind: ReferenceKind::TranscriptBackground,
                    source: source.clone(),
                    revision: revision.clone(),
                };
                if background.text != selected_text && !next.contains(&background) {
                    next.push(background);
                    if let Err(error) = assistant::validate(&next) {
                        next.pop();
                        notice = Some(format!("已添加选中字幕，全文背景未加入。{error}"));
                    }
                }
            }
        }
        self.lib
            .set_setting("assistant_reference_draft", &serde_json::to_string(&next)?)?;
        self.assistant.references = next;
        self.assistant.expanded = true;
        self.assistant.error.clear();
        self.assistant.offer = None;
        self.open_assistant(window, cx);
        self.inputs["question"].update(cx, |state, cx| state.focus(window, cx));
        if let Some(notice) = notice {
            self.report_status(FeedbackKind::Info, notice);
        }
        Ok(())
    }
    /// Called after an actual mouse drag, before another click can clear TextView's
    /// native selection. Copy targets the original focused element, then restores
    /// the clipboard. No stale clipboard contents can become an offered reference.
    pub(super) fn offer_assistant_selection(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page == "settings"
            || self.page == "meditation"
            || (self.page == "listening" && self.audio.blind.enabled)
        {
            return;
        }
        let press = self.assistant.press.or(self.assistant.last_press);
        let assistant_input_focused = self
            .inputs
            .get("question")
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window));
        let source = if self.assistant.press.is_none() && assistant_input_focused {
            // Keyboard focus moved to the composer; stale video selections must
            // not be used for a shortcut quote.
            SelectionSource::Other
        } else {
            self.assistant.last_source
        };
        let in_assistant = source == SelectionSource::Assistant;
        let from_transcript = self.page == "video"
            && self.video.transcript_open
            && source == SelectionSource::Transcript;
        if from_transcript && let Some(text) = self.transcript_selection_text() {
            let (source, revision) = self
                .subtitle_source()
                .map(|(source, revision)| (Some(source), Some(revision)))
                .unwrap_or((None, None));
            self.assistant.offer_transcript = Some(self.video.transcript.text.clone());
            self.assistant.offer = Some((
                Reference {
                    text,
                    kind: ReferenceKind::SelectedSubtitle,
                    source,
                    revision,
                },
                position,
            ));
            cx.notify();
            return;
        }
        let selected = if !in_assistant
            && !assistant_input_focused
            && (self.subtitle_text.borrow().selection_from_press(press)
                || (press.is_none() && self.subtitle_text.borrow().focus.is_focused(window)))
        {
            self.subtitle_text.borrow().selection_text()
        } else {
            String::new()
        };
        if matches!(self.page.as_str(), "video" | "listening") && !selected.is_empty() {
            self.assistant.offer_transcript = None;
            self.assistant.offer = Some((
                Reference {
                    text: selected,
                    kind: ReferenceKind::SelectedSubtitle,
                    ..Default::default()
                },
                position,
            ));
            cx.notify();
            return;
        }
        let view = cx.entity().downgrade();
        let focus = window.focused(cx);
        let page = self.page.clone();
        let handle = window.window_handle();
        // Finish the input callback before rendering the final selection. Drawing
        // while AppView is leased would recurse; requesting animation here would
        // access GPUI's paint-only stack. This also works in hidden/minimized windows.
        cx.defer(move |cx| {
            let _ = handle.update(cx, move |_, window, cx| {
                window.draw(cx).clear();
                if !focus.as_ref().is_some_and(|focus| focus.is_focused(window)) {
                    return;
                }
                let previous = cx.read_from_clipboard();
                let sentinel = format!("clarora-no-selection-{}", id());
                cx.write_to_clipboard(ClipboardItem::new_string(sentinel.clone()));
                window.dispatch_action(Box::new(gpui_component::input::Copy), cx);
                cx.defer(move |cx| {
                    let selected = cx
                        .read_from_clipboard()
                        .and_then(|item| item.text())
                        .unwrap_or_default();
                    cx.write_to_clipboard(
                        previous.unwrap_or_else(|| ClipboardItem::new_string(String::new())),
                    );
                    if selected != sentinel
                        && !selected.trim().is_empty()
                        && selected.chars().count() <= 120_000
                    {
                        let _ = view.update(cx, |this, cx| {
                            if this.page == page {
                                let (kind, source, revision) = if from_transcript {
                                    let (source, revision) = this
                                        .subtitle_source()
                                        .map(|(source, revision)| (Some(source), Some(revision)))
                                        .unwrap_or((None, None));
                                    (ReferenceKind::SelectedSubtitle, source, revision)
                                } else {
                                    (ReferenceKind::Plain, None, None)
                                };
                                this.assistant.offer_transcript = None;
                                this.assistant.offer = Some((
                                    Reference {
                                        text: selected,
                                        kind,
                                        source,
                                        revision,
                                    },
                                    position,
                                ));
                                cx.notify();
                            }
                        });
                    }
                });
            });
        });
        cx.notify();
    }
    pub(super) fn selection_offer(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let ui = self.ui_lang;
        let (reference, position) = self.assistant.offer.as_ref()?;
        Some(
            div()
                .absolute()
                .left(
                    position
                        .x
                        .min(window.viewport_size().width - px(240.))
                        .max(px(8.)),
                )
                .top(
                    (position.y + px(12.))
                        .min(window.viewport_size().height - px(52.))
                        .max(px(8.)),
                )
                .p_1()
                .w(px(232.))
                .h(px(44.))
                .occlude()
                .flex()
                .items_center()
                .gap_1()
                .rounded_lg()
                .shadow_lg()
                .bg(cx.theme().background)
                .border_1()
                .border_color(cx.theme().border)
                .child(
                    self.assistant_button(
                        "selection-copy",
                        ui.text("复制", "Copiar"),
                        Action::CopySelection(reference.text.clone()),
                        cx,
                    )
                    .flex_1(),
                )
                .child(
                    self.assistant_button(
                        "selection-ask-ai",
                        ui.text("问 AI", "Preguntar a la IA"),
                        Action::AssistantQuote(reference.clone()),
                        cx,
                    )
                    .primary()
                    .flex_1(),
                )
                .into_any_element(),
        )
    }
    fn assistant_quote_view(
        &self,
        key: String,
        reference: &Reference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .p_3()
            .rounded_lg()
            .bg(cx.theme().muted)
            .flex()
            .flex_col()
            .gap_2()
            .child(
                TextView::html(
                    SharedString::from(key),
                    format!(
                        "<p>{}</p>",
                        reference
                            .text
                            .replace('&', "&amp;")
                            .replace('<', "&lt;")
                            .replace('>', "&gt;")
                            .replace('\n', "<br/>")
                    ),
                    window,
                    cx,
                )
                .selectable(true),
            )
            .into_any_element()
    }
    pub(super) fn assistant_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        mount: Mount,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let history_view = if let Some(view) = &self.assistant.history_view {
            view.clone()
        } else {
            let owner = cx.entity().downgrade();
            let view = cx.new(|_| super::assistant_history_ui::HistoryView::new(owner, self));
            self.assistant.history_view = Some(view.clone());
            view
        };
        let history = AnyView::from(history_view)
            .cached(StyleRefinement::default().flex_1().min_h_0().min_w_0());
        let mut composer = div()
            .id("assistant-composer-content")
            .flex_shrink_0()
            .p_4()
            .border_t_1()
            .border_color(cx.theme().border)
            .flex()
            .flex_col()
            .gap_3();
        if !self.assistant.references.is_empty() {
            let refs = self.assistant.references.clone();
            let groups = assistant::group_indices(&refs);
            let mut attachments = div()
                .id("assistant-draft-references")
                .max_h(px(if self.assistant.expanded { 200. } else { 94. }))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_2();
            for (i, reference) in refs.iter().enumerate() {
                let row = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().text_xs().child(match ui {
                        UiLang::Zh => format!(
                            "材料 {} · {} · {} 字符",
                            groups.get(i).copied().unwrap_or(0) + 1,
                            reference.kind.label(),
                            reference.text.chars().count()
                        ),
                        UiLang::Es => format!(
                            "Material {} · {} · {} caracteres",
                            groups.get(i).copied().unwrap_or(0) + 1,
                            reference.kind.label(),
                            reference.text.chars().count()
                        ),
                    }))
                    .child(self.assistant_button(
                        format!("remove-ref-{i}"),
                        ui.text("移除", "Quitar"),
                        Action::AssistantRemove(i),
                        cx,
                    ));
                attachments = attachments.child(row);
                if self.assistant.expanded {
                    attachments = attachments.child(self.assistant_quote_view(
                        format!("draft-ref-{i}"),
                        reference,
                        window,
                        cx,
                    ));
                }
            }
            if !self.assistant.references.is_empty() {
                composer = composer.child(
                    div()
                        .flex()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            self.assistant_button(
                                "prompt-explain",
                                ui.text("解释用法", "Explicar el uso"),
                                Action::AssistantPrompt(
                                    ui.text("请解释选中的文字，说明重点词语和用法。", "Explica el texto seleccionado, sus palabras clave y su uso.").into(),
                                ),
                                cx,
                            )
                            .disabled(self.chat.running || self.chat.is_loading()),
                        )
                        .child(
                            self.assistant_button(
                                "prompt-translate",
                                if clarora_gpui::language::TargetLang::from_library(&self.lib)
                                    == clarora_gpui::language::TargetLang::Es
                                {
                                    ui.text("翻译成西班牙语", "Traducir al español")
                                } else {
                                    ui.text("翻译成中文", "Traducir al chino")
                                },
                                Action::AssistantPrompt(
                                    clarora_gpui::language::TargetLang::from_library(&self.lib)
                                        .selection_translation_prompt()
                                        .into(),
                                ),
                                cx,
                            )
                            .disabled(self.chat.running || self.chat.is_loading()),
                        )
                        .child(
                            self.assistant_button(
                                "prompt-examples",
                                ui.text("举个例子", "Dar un ejemplo"),
                                Action::AssistantPrompt(
                                    ui.text("请解释选中的表达，并给出两个使用例句。", "Explica la expresión seleccionada y da dos ejemplos de uso.").into(),
                                ),
                                cx,
                            )
                            .disabled(self.chat.running || self.chat.is_loading()),
                        ),
                );
            }
            composer =
                composer
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).child(
                                match ui {
                                    UiLang::Zh => format!("待发送引用 · {} 份", refs.len()),
                                    UiLang::Es => format!("Citas para enviar · {}", refs.len()),
                                },
                            ))
                            .child(self.assistant_button(
                                "expand-reference",
                                if self.assistant.expanded {
                                    ui.text("收起原文", "Ocultar original")
                                } else {
                                    ui.text("查看完整原文", "Ver texto completo")
                                },
                                Action::AssistantReferenceDetails,
                                cx,
                            )),
                    )
                    .child(attachments);
        } else {
            composer = composer.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "本次未附加引用，仅发送你的问题和本会话历史。",
                        "Se enviará tu pregunta y el historial de esta conversación.",
                    )),
            );
        }
        composer = composer
            .child(self.assistant_button(
                "assistant-ai-settings",
                if self.chatgpt.snapshot.enabled {
                    self.chatgpt
                        .snapshot
                        .current()
                        .map(|p| match ui {
                            UiLang::Zh => format!(
                                "ChatGPT · {} · 设置",
                                if p.model.is_empty() {
                                    "请选择模型"
                                } else {
                                    &p.model
                                }
                            ),
                            UiLang::Es => format!(
                                "ChatGPT · {} · Ajustes",
                                if p.model.is_empty() {
                                    "请选择模型"
                                } else {
                                    &p.model
                                }
                            ),
                        })
                        .unwrap_or_else(|| {
                            ui.text(
                                "ChatGPT · 请登录 · 设置",
                                "ChatGPT · Inicia sesión · Ajustes",
                            )
                            .into()
                        })
                } else {
                    self.data
                        .saved_ai
                        .as_ref()
                        .map(|config| match ui {
                            UiLang::Zh => format!(
                                "{} · {} · 设置",
                                ai::provider_label(&config.provider),
                                if config.model.trim().is_empty() {
                                    "请选择模型"
                                } else {
                                    config.model.as_str()
                                }
                            ),
                            UiLang::Es => format!(
                                "{} · {} · Ajustes",
                                ai::provider_label(&config.provider),
                                if config.model.trim().is_empty() {
                                    "请选择模型"
                                } else {
                                    config.model.as_str()
                                }
                            ),
                        })
                        .unwrap_or_else(|| {
                            ui.text(
                                "自定义 AI 服务 · 请选择模型 · 设置",
                                "Servicio de IA personalizado · Selecciona un modelo · Ajustes",
                            )
                            .into()
                        })
                },
                Action::Page("settings".into()),
                cx,
            ))
            .child(
                div()
                    .id("assistant-question-click-target")
                    .flex_shrink_0()
                    .child(
                        Input::new(&self.inputs["question"])
                            .disabled(self.chat.running || self.chat.is_loading()),
                    )
                    .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                        let ClickEvent::Mouse(click) = event else {
                            return;
                        };
                        // Leave ordinary caret placement and drag selection to the editor.
                        if click.up.button != MouseButton::Left
                            || click.up.click_count != 2
                            || (click.up.position - click.down.position).magnitude() > 4.
                            || this.chat.running
                            || this.chat.is_loading()
                        {
                            return;
                        }
                        let selectable = this.inputs["question"].update(cx, |state, cx| {
                            if state.marked_text_range(window, cx).is_some() {
                                return false;
                            }
                            state.focus(window, cx);
                            true
                        });
                        if selectable {
                            window.dispatch_action(Box::new(gpui_component::input::SelectAll), cx);
                        }
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        self.assistant_button(
                            "assistant-reference-current",
                            ui.text("引用当前材料", "Citar material actual"),
                            Action::AssistantCurrent,
                            cx,
                        )
                        .disabled(self.chat.running),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(if cfg!(target_os = "macos") {
                                ui.text(
                                    "Enter 换行 · ⌘ Enter 发送",
                                    "Intro para otra línea · ⌘ Intro para enviar",
                                )
                            } else {
                                ui.text(
                                    "Enter 换行 · Ctrl Enter 发送",
                                    "Intro para otra línea · Ctrl Intro para enviar",
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        self.assistant_button(
                            "ask",
                            ui.text("发送问题", "Enviar pregunta"),
                            Action::Chat,
                            cx,
                        )
                        .primary()
                        .disabled(self.tasks.foreground.is_running() || self.chat.is_loading()),
                    )
                    .child(
                        self.assistant_button(
                            "cancel-ai",
                            ui.text("停止回答", "Detener respuesta"),
                            Action::Cancel,
                            cx,
                        )
                        .disabled(!self.chat.running),
                    )
                    .child(
                        self.assistant_button(
                            "save-answer",
                            ui.text("存为问答卡", "Guardar como tarjeta de preguntas"),
                            Action::SaveAnswer,
                            cx,
                        )
                        .disabled(
                            self.chat.running
                                || self.chat.is_loading()
                                || self.chat.history.is_empty()
                                || !self.assistant.error.is_empty(),
                        ),
                    ),
            );
        let composer = div()
            .id("assistant-composer-scroll")
            .flex_shrink_0()
            .max_h(px(
                (f32::from(window.viewport_size().height) * 0.62).max(150.)
            ))
            .overflow_y_scroll()
            .child(composer);
        let mut header = div()
            .flex_shrink_0()
            .p_4()
            .border_b_1()
            .border_color(cx.theme().border)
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
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(ui.text("✦ 学习助手", "✦ Asistente de estudio")),
                    )
                    .child(self.assistant_button(
                        "close-assistant",
                        if mount == Mount::Column {
                            ui.text("收起", "Ocultar")
                        } else if matches!(self.page.as_str(), "video" | "listening") {
                            ui.text("返回字幕", "Volver a los subtítulos")
                        } else {
                            ui.text("返回学习", "Volver al estudio")
                        },
                        Action::Assistant,
                        cx,
                    )),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(if self.assistant.legacy {
                        ui.text("当前材料的历史会话", "Conversaciones sobre este material")
                    } else {
                        ui.text(
                            "全局对话 · 切换栏目继续聊",
                            "Conversación general · Continúa desde cualquier pantalla",
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(self.assistant_button(
                        "chat-history",
                        ui.text("历史", "Historial"),
                        Action::AssistantSessions,
                        cx,
                    ))
                    .child(
                        self.assistant_button(
                            "chat-new",
                            ui.text("新对话", "Nueva conversación"),
                            Action::ChatSession(String::new()),
                            cx,
                        )
                        .disabled(self.chat.running || self.chat.is_loading()),
                    )
                    .child(self.assistant_button(
                        "assistant-wide",
                        match self.assistant.width_mode {
                            ColumnWidth::Default => ui.text("加宽", "Ampliar"),
                            ColumnWidth::Wide => ui.text("紧凑", "Reducir"),
                        },
                        Action::AssistantWide,
                        cx,
                    )),
            );
        if self.assistant.sessions_open {
            let mut sessions = div()
                .id("assistant-sessions")
                .max_h(px(160.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_2()
                .child(self.assistant_button(
                    "assistant-scope",
                    if self.assistant.legacy {
                        ui.text("返回全局会话", "Volver a la conversación general")
                    } else {
                        ui.text(
                            "查看当前材料的旧会话",
                            "Ver conversaciones anteriores sobre este material",
                        )
                    },
                    Action::AssistantLegacy,
                    cx,
                ));
            for (i, session) in self.chat.sessions.iter().enumerate() {
                sessions = sessions.child(
                    self.assistant_button(
                        format!("session-{i}"),
                        session.title.clone(),
                        Action::ChatSession(session.id.clone()),
                        cx,
                    )
                    .disabled(self.chat.running),
                );
            }
            header = header.child(sessions);
        }
        let error = if !self.assistant.error.is_empty() {
            self.assistant.error.clone()
        } else {
            self.chat.error.clone()
        };
        let width = self
            .assistant_width
            .max(assistant::MIN_COLUMN)
            .min(f32::from(window.viewport_size().width) - 16.);
        let mut root = div().id("global-assistant").h_full().flex();
        root = match mount {
            Mount::Column => root.w(px(width)).flex_shrink_0(),
            Mount::Page => root.w_full().min_w_0().flex_1(),
        };
        root.flex_col()
            .bg(cx.theme().background)
            .border_l_1()
            .border_color(cx.theme().border)
            .shadow_lg()
            .overflow_hidden()
            // The sidebar overlays selectable content with independent mouse hitboxes.
            .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, _, _| {
                this.assistant.last_source = SelectionSource::Assistant;
            }))
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("assistant-header-scroll")
                    .flex_shrink_0()
                    .max_h(px((f32::from(window.viewport_size().height) * 0.3).max(72.)))
                    .overflow_y_scroll()
                    .child(header),
            )
            .child(history)
            .when(!error.is_empty(), |v| {
                v.child(
                    div()
                        .px_4()
                        .py_2()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().danger)
                                .child(error.split("\n诊断：").next().unwrap_or("").to_string()),
                        )
                        .child(
                            div().child(
                                self.assistant_button(
                                    "assistant-copy-error",
                                    ui.text("复制错误详情", "Copiar detalles del error"),
                                    Action::CopySelection(error.clone()),
                                    cx,
                                )
                                .outline()
                                .h(px(32.)),
                            ),
                        ),
                )
            })
            .when(self.chat.is_loading(), |v| {
                v.child(
                    div()
                        .px_4()
                        .text_xs()
                        .child(ui.text("正在恢复会话…", "Restaurando conversación…")),
                )
            })
            .child(composer)
            .into_any_element()
    }
}
