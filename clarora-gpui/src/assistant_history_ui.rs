//! A cached history viewport. Typing in the independent composer must not rebuild Markdown.
use super::*;
use clarora_gpui::assistant::{self, Reference};
#[cfg(debug_assertions)]
use std::{cell::Cell, rc::Rc};

struct Model {
    ui_lang: UiLang,
    context: String,
    chat_id: String,
    request: Option<clarora_gpui::chat_store::Request>,
    history: Vec<Value>,
    output: String,
    reasoning: String,
    reasoning_open: bool,
    running: bool,
    pending: Option<(String, Vec<Reference>)>,
    error: String,
    failed_output: String,
    expanded_turn: Option<usize>,
}
impl Model {
    fn capture(app: &AppView) -> Self {
        Self {
            ui_lang: app.ui_lang,
            context: app.chat.context.clone(),
            chat_id: app.chat.id.clone(),
            request: app.chat.current_request(),
            history: app.chat.history.clone(),
            output: app.chat.output.clone(),
            reasoning: app.chat.reasoning.clone(),
            reasoning_open: app.chat.reasoning_open,
            running: app.chat.running,
            pending: app.assistant.pending.clone(),
            error: app.assistant.error.clone(),
            failed_output: app.assistant.failed_output.clone(),
            expanded_turn: app.assistant.expanded_turn,
        }
    }
    fn matches(&self, app: &AppView) -> bool {
        self.ui_lang == app.ui_lang
            && self.context == app.chat.context
            && self.chat_id == app.chat.id
            && self.request == app.chat.current_request()
            && self.history == app.chat.history
            && self.output == app.chat.output
            && self.reasoning == app.chat.reasoning
            && self.reasoning_open == app.chat.reasoning_open
            && self.running == app.chat.running
            && self.pending == app.assistant.pending
            && self.error == app.assistant.error
            && self.failed_output == app.assistant.failed_output
            && self.expanded_turn == app.assistant.expanded_turn
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TurnEntry {
    Message { index: usize, paired: bool },
    Pending,
}

fn build_turns(model: &Model) -> Vec<TurnEntry> {
    let messages = &model.history;
    let mut turns = Vec::new();
    let mut i = 0;
    while let Some(message) = messages.get(i) {
        let user = message["role"] == "user";
        let paired = user
            && messages
                .get(i + 1)
                .is_some_and(|m| m["role"] == "assistant");
        turns.push(TurnEntry::Message { index: i, paired });
        i += if paired { 2 } else { 1 };
    }
    if model.pending.is_some() {
        turns.push(TurnEntry::Pending);
    }
    turns
}

const STREAM_PAINT_INTERVAL: Duration = Duration::from_millis(120);

pub(super) struct HistoryView {
    owner: WeakEntity<AppView>,
    model: Model,
    turns: Vec<TurnEntry>,
    scroll: ScrollHandle,
    conversation_list: ListState,
    show_conversation: bool,
    last_stream_paint: Option<Instant>,
    #[cfg(debug_assertions)]
    mode_bounds: Rc<Cell<Option<[Bounds<Pixels>; 2]>>>,
    #[cfg(debug_assertions)]
    builds: Rc<Cell<u64>>,
}
impl HistoryView {
    pub fn new(owner: WeakEntity<AppView>, app: &AppView) -> Self {
        let model = Model::capture(app);
        let turns = build_turns(&model);
        let conversation_list = app.assistant.conversation_list.clone();
        conversation_list.reset(turns.len());
        Self {
            owner,
            model,
            turns,
            scroll: app.assistant.scroll.clone(),
            conversation_list,
            show_conversation: false,
            last_stream_paint: None,
            #[cfg(debug_assertions)]
            mode_bounds: Default::default(),
            #[cfg(debug_assertions)]
            builds: app.assistant.debug_history_builds.clone(),
        }
    }
    /// Called by the parent before including the child, never while child Render runs.
    /// Compare actual values, including equal-length replacements.
    pub fn sync(&mut self, app: &AppView, cx: &mut Context<Self>) {
        if self.model.matches(app) {
            return;
        }
        let stream_only = app.chat.running
            && self.model.running
            && self.model.chat_id == app.chat.id
            && self.model.context == app.chat.context
            && self.model.request == app.chat.current_request()
            && self.model.history.len() == app.chat.history.len()
            && self.model.pending == app.assistant.pending
            && self.model.expanded_turn == app.assistant.expanded_turn
            && self.model.reasoning_open == app.chat.reasoning_open
            && self.model.error == app.assistant.error
            && self.model.failed_output == app.assistant.failed_output;
        if stream_only
            && self
                .last_stream_paint
                .is_some_and(|last| last.elapsed() < STREAM_PAINT_INTERVAL)
        {
            return;
        }
        let next = Model::capture(app);
        self.last_stream_paint = next.running.then(Instant::now);
        let next_turns = build_turns(&next);
        let reset = self.model.chat_id != next.chat_id
            || self.model.context != next.context
            || (next.request.is_some() && self.model.request != next.request);
        let old_len = self.turns.len();
        let new_len = next_turns.len();
        if reset {
            self.show_conversation = false;
            self.scroll.set_offset(Point::default());
            self.conversation_list.reset(new_len);
        } else if old_len != new_len {
            let common = self
                .turns
                .iter()
                .zip(next_turns.iter())
                .take_while(|(a, b)| a == b)
                .count();
            self.conversation_list
                .splice(common..old_len, new_len.saturating_sub(common));
        } else if new_len > 0
            && (self.model.output != next.output
                || self.model.reasoning != next.reasoning
                || self.model.reasoning_open != next.reasoning_open
                || self.model.error != next.error
                || self.model.failed_output != next.failed_output
                || self.model.history != next.history
                || self.model.expanded_turn != next.expanded_turn)
        {
            // Only re-measure the affected turn(s) instead of resetting scroll to the top.
            if self.model.expanded_turn != next.expanded_turn {
                let top = self.conversation_list.logical_scroll_top();
                let mut touched = false;
                for target in [self.model.expanded_turn, next.expanded_turn]
                    .into_iter()
                    .flatten()
                {
                    if let Some(pos) = next_turns.iter().position(|entry| {
                        matches!(entry, TurnEntry::Message { index, .. } if *index == target)
                    }) {
                        self.conversation_list.splice(pos..(pos + 1), 1);
                        touched = true;
                    }
                }
                if touched {
                    self.conversation_list.scroll_to(top);
                }
            } else {
                self.conversation_list.splice((new_len - 1)..new_len, 1);
            }
        }
        self.model = next;
        self.turns = next_turns;
        cx.notify();
    }
    #[cfg(debug_assertions)]
    pub(super) fn mode_bounds(&self) -> Option<[Bounds<Pixels>; 2]> {
        self.mode_bounds.get()
    }
    fn button(
        &self,
        key: impl Into<SharedString>,
        label: impl Into<SharedString>,
        action: Action,
        cx: &Context<Self>,
    ) -> Button {
        let icon = match &action {
            Action::AssistantCopy(_) => Some("copy"),
            _ => None,
        };
        let owner = self.owner.clone();
        Button::new(ElementId::Name(key.into()))
            .label(label)
            .small()
            .with_size(gpui_component::Size::Medium)
            .px_3()
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(cx.theme().muted)
                    .foreground(cx.theme().foreground)
                    .hover(cx.theme().accent)
                    .active(cx.theme().primary.opacity(0.2)),
            )
            .border_color(cx.theme().primary.opacity(0.3))
            .when_some(icon, |button, icon| {
                button.icon(Icon::default().path(format!("ui/{icon}.svg")))
            })
            .on_click(move |_, window, cx| {
                let _ = owner.update(cx, |app, cx| app.handle(action.clone(), window, cx));
            })
    }
    fn quote(
        &self,
        key: String,
        reference: &Reference,
        _window: &mut Window,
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
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(reference.kind.label()),
            )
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
                )
                .selectable(true),
            )
            .into_any_element()
    }
}
pub(super) fn answer_table_style() -> StyleRefinement {
    let mut table_style = StyleRefinement::default();
    table_style.overflow.x = Some(Overflow::Scroll);
    table_style
}

pub(super) fn render_answer_markdown(id: &str, answer: &str) -> AnyElement {
    // gpui-kit 1.0 (gpui-base 1.0) natively supports drag-selection across
    // Markdown table cells, rows, and surrounding blocks inside TextView.
    // Enable horizontal scroll on tables so wide tables in the narrow
    // assistant sidebar remain readable and selectable without clipping.
    TextView::markdown(SharedString::from(id.to_string()), answer.to_string())
        .style(gpui_component::text::TextViewStyle::default().table(answer_table_style()))
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .selectable(true)
        .into_any_element()
}

struct Turn<'a> {
    index: usize,
    turn_number: usize,
    answer_index: Option<usize>,
    question: Option<&'a str>,
    references: Vec<Reference>,
    answer: Option<&'a str>,
    status: &'static str,
    current: bool,
    complete: bool,
}

impl HistoryView {
    fn turn(
        &self,
        turn: Turn<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut card = div()
            .id(("assistant-turn", turn.index))
            .flex_shrink_0()
            .rounded_xl()
            .overflow_hidden()
            .border_1()
            .border_color(if turn.current {
                cx.theme().primary.opacity(0.55)
            } else {
                cx.theme().border
            })
            .when(turn.current, |card| card.border_l_4())
            .bg(cx.theme().background)
            .flex()
            .flex_col();
        let turn_badge = div()
            .flex_none()
            .px_2()
            .py_0p5()
            .rounded_full()
            .bg(if turn.current {
                cx.theme().primary.opacity(0.16)
            } else {
                cx.theme().muted
            })
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if turn.current {
                cx.theme().primary
            } else {
                cx.theme().muted_foreground
            })
            .child(match self.model.ui_lang {
                UiLang::Zh => format!("第 {} 轮", turn.turn_number),
                UiLang::Es => format!("Turno {}", turn.turn_number),
            });
        if let Some(question) = turn.question {
            let expanded = self.model.expanded_turn == Some(turn.index);
            let label = if expanded {
                "收起".into()
            } else if turn.references.is_empty() {
                "查看问题".into()
            } else {
                format!("问题与引用 · {}", turn.references.len())
            };
            let mut header = div()
                .px_4()
                .py_2p5()
                .bg(cx.theme().secondary.opacity(0.75))
                .border_b_1()
                .border_color(cx.theme().border)
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(turn_badge)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().foreground)
                                .truncate()
                                .child(question.split_whitespace().collect::<Vec<_>>().join(" ")),
                        )
                        .child(
                            self.button(
                                format!("turn-ref-{}", turn.index),
                                label,
                                Action::AssistantTurnReference(turn.index),
                                cx,
                            )
                            .small()
                            .flex_shrink_0(),
                        ),
                );
            if expanded {
                header = header.child(
                    TextView::markdown(("assistant-question", turn.index), question.to_string())
                        .selectable(true),
                );
                for (i, reference) in turn.references.iter().enumerate() {
                    header = header.child(self.quote(
                        format!("sent-ref-{}-{i}", turn.index),
                        reference,
                        window,
                        cx,
                    ));
                }
            }
            card = card.child(header);
        }
        let mut body = div().p_4().flex().flex_col().gap_3().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when(turn.question.is_none(), |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(cx.theme().muted)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().muted_foreground)
                                    .child(match self.model.ui_lang {
                                        UiLang::Zh => format!("第 {} 轮", turn.turn_number),
                                        UiLang::Es => format!("Turno {}", turn.turn_number),
                                    }),
                            )
                        })
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().primary)
                                .child(if turn.current {
                                    "✦ 本轮回答"
                                } else {
                                    "✦ Clarora · 回答"
                                }),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(turn.status),
                ),
        );
        if let Some(answer) = turn.answer.filter(|s| !s.is_empty()) {
            body = body.child(self.answer_view(turn.index, answer));
            if turn.complete {
                let mut actions = div()
                    .pt_2()
                    .border_t_1()
                    .border_color(cx.theme().border.opacity(0.6))
                    .flex()
                    .gap_2()
                    .child(
                        self.button(
                            format!("copy-answer-{}", turn.index),
                            "复制回答",
                            Action::AssistantCopy(answer.to_string()),
                            cx,
                        )
                        .small(),
                    );
                if let Some(answer_index) = turn.answer_index {
                    actions = actions.child(
                        self.button(
                            format!("extract-skill-answer-{answer_index}"),
                            self.model
                                .ui_lang
                                .text("提炼为 Skill", "Extraer como Skill"),
                            Action::Skill(crate::domains::skills::Command::StartChat(answer_index)),
                            cx,
                        )
                        .small(),
                    );
                }
                body = body.child(actions);
            }
        }
        if turn.current && !self.model.reasoning.is_empty() {
            body = body.child(
                div().flex().child(
                    self.button(
                        "toggle-reasoning",
                        if self.model.reasoning_open {
                            "收起思考过程"
                        } else {
                            "查看思考过程"
                        },
                        Action::ToggleReasoning,
                        cx,
                    )
                    .small(),
                ),
            );
            if self.model.reasoning_open {
                body = body.child(
                    TextView::markdown("assistant-reasoning", self.model.reasoning.clone())
                        .selectable(true),
                );
            }
        }
        card.child(body)
    }
    fn answer_view(&self, index: usize, answer: &str) -> AnyElement {
        render_answer_markdown(&format!("assistant-answer-{index}"), answer)
    }

    fn view_button(&self, conversation: bool, cx: &mut Context<Self>) -> Button {
        let active = self.show_conversation == conversation;
        let owner = self.owner.clone();
        let history = cx.weak_entity();
        Button::new(if conversation {
            "assistant-view-conversation"
        } else {
            "assistant-view-current"
        })
        .label(if conversation {
            "整段对话"
        } else {
            "本轮回答 ↑"
        })
        .small()
        .outline()
        .when(active, |b| b.primary())
        .on_click(move |_, _, cx| {
            let _ = owner.update(cx, |app, cx| {
                if !conversation {
                    app.assistant.expanded_turn = None;
                }
                let _ = history.update(cx, |this, cx| {
                    this.show_conversation = conversation;
                    this.sync(app, cx);
                    if this.show_conversation {
                        this.conversation_list.reset(this.turns.len());
                    } else {
                        this.scroll.set_offset(Point::default());
                    }
                    cx.notify();
                });
            });
        })
    }
    fn render_turn_entry(
        &self,
        entry: TurnEntry,
        turn_number: usize,
        latest: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let messages = &self.model.history;
        let end = messages.len();
        match entry {
            TurnEntry::Message { index, paired } => {
                let Some(message) = messages.get(index) else {
                    return div().into_any_element();
                };
                let user = message["role"] == "user";
                let answer = if paired {
                    Some(&messages[index + 1])
                } else {
                    (!user).then_some(message)
                };
                let mut references = assistant::references(message);
                if references.is_empty()
                    && let Some(text) = message["reference"].as_str().filter(|s| !s.is_empty())
                {
                    references.push(Reference {
                        text: assistant::plain_reference(text),
                        ..Default::default()
                    });
                }
                self.turn(
                    Turn {
                        index,
                        turn_number,
                        answer_index: if paired {
                            Some(index + 1)
                        } else {
                            (!user).then_some(index)
                        },
                        question: user.then(|| message["content"].as_str().unwrap_or_default()),
                        references,
                        answer: answer.and_then(|m| m["content"].as_str()),
                        status: if answer.is_some() {
                            "已完成"
                        } else {
                            "暂无回答"
                        },
                        current: index == latest,
                        complete: answer.is_some(),
                    },
                    window,
                    cx,
                )
                .into_any_element()
            }
            TurnEntry::Pending => {
                let Some((question, references)) = &self.model.pending else {
                    return div().into_any_element();
                };
                let (answer, status) = if !self.model.error.is_empty() {
                    (self.model.failed_output.as_str(), "未完成")
                } else if self.model.output.is_empty() {
                    ("", "等待回复")
                } else if self.model.running {
                    (self.model.output.as_str(), "正在回答…")
                } else {
                    (self.model.output.as_str(), "正在保存…")
                };
                self.turn(
                    Turn {
                        index: end,
                        turn_number,
                        answer_index: None,
                        question: Some(question),
                        references: references.clone(),
                        answer: Some(answer),
                        status,
                        current: true,
                        complete: false,
                    },
                    window,
                    cx,
                )
                .into_any_element()
            }
        }
    }
}

impl Render for HistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(debug_assertions)]
        self.builds.set(self.builds.get().saturating_add(1));
        let messages = &self.model.history;
        let end = messages.len();
        let latest = if self.model.pending.is_some() {
            end
        } else if end >= 2
            && messages[end - 2]["role"] == "user"
            && messages[end - 1]["role"] == "assistant"
        {
            end - 2
        } else {
            end.saturating_sub(1)
        };
        let empty = end == 0 && self.model.pending.is_none();
        let body: AnyElement = if !empty && self.show_conversation {
            // Virtualized list: only visible turns are laid out, Markdown-shaped,
            // and painted during scrolling, eliminating lag in long conversations.
            let list_state = self.conversation_list.clone();
            let scrollbar_state = self.conversation_list.clone();
            div()
                .id("assistant-history")
                .relative()
                .flex_1()
                .w_full()
                .min_h_0()
                .bg(cx.theme().secondary.opacity(0.45))
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(
                    list(
                        list_state,
                        cx.processor(move |this, row_idx: usize, window, cx| {
                            let Some(&entry) = this.turns.get(row_idx) else {
                                return div().into_any_element();
                            };
                            div()
                                .w_full()
                                .px_4()
                                .when(row_idx == 0, |v| v.pt_4())
                                .pb_5()
                                .child(this.render_turn_entry(
                                    entry,
                                    row_idx + 1,
                                    latest,
                                    window,
                                    cx,
                                ))
                                .into_any_element()
                        }),
                    )
                    .size_full()
                    .pr_2(),
                )
                .child(Scrollbar::vertical(&scrollbar_state).mode(ScrollbarMode::Hover))
                .into_any_element()
        } else {
            let mut history = div()
                .id("assistant-history")
                .track_scroll(&self.scroll)
                .flex_1()
                .w_full()
                .min_h_0()
                .overflow_y_scroll()
                .p_4()
                .flex()
                .flex_col()
                .gap_4()
                .on_scroll(|_, _, cx| cx.stop_propagation());
            if empty {
                history = history.child(div().py_6().flex().flex_col().gap_3()
                    .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("选一段文字，从这里问起"))
                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child("在字幕、电子书、闪卡或写作中拖选文字，点击浮出的「问 AI」。引用会先放在下方，确认后再发送。"))
                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child("也可以直接提问。切换栏目仍保留这段对话。")));
            } else if let Some(&entry) = self.turns.last() {
                let turn_number = self.turns.len().max(1);
                history =
                    history.child(self.render_turn_entry(entry, turn_number, latest, window, cx));
            }
            history.into_any_element()
        };
        let controls = div()
            .flex_shrink_0()
            .flex()
            .gap_2()
            .px_4()
            .py_2()
            .bg(cx.theme().muted)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(self.view_button(false, cx))
            .child(self.view_button(true, cx));
        #[cfg(debug_assertions)]
        let controls = {
            let bounds = self.mode_bounds.clone();
            controls.on_children_prepainted(move |children, _, _| {
                bounds.set(children.try_into().ok());
            })
        };
        div()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .when(!empty, |v| v.child(controls))
            .child(body)
    }
}
