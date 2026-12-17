//! A cached history viewport. Typing in the independent composer must not rebuild Markdown.
use super::*;
use clarora_gpui::assistant::{self, Reference};
use gpui_kit::base::TextSelection;
#[cfg(debug_assertions)]
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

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
    answer_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    #[cfg(debug_assertions)]
    answer_bounds_by_turn: Rc<RefCell<BTreeMap<usize, Bounds<Pixels>>>>,
    #[cfg(debug_assertions)]
    conversation_rows: Rc<RefCell<Vec<Vec<Bounds<Pixels>>>>>,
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
            answer_bounds: Default::default(),
            #[cfg(debug_assertions)]
            answer_bounds_by_turn: Default::default(),
            #[cfg(debug_assertions)]
            conversation_rows: Default::default(),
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
    #[cfg(debug_assertions)]
    pub(super) fn answer_bounds(&self) -> Option<Bounds<Pixels>> {
        self.answer_bounds.get()
    }
    #[cfg(debug_assertions)]
    pub(super) fn answer_bounds_for_turn(&self, turn_number: usize) -> Option<Bounds<Pixels>> {
        self.answer_bounds_by_turn
            .borrow()
            .get(&turn_number)
            .copied()
    }
    #[cfg(debug_assertions)]
    pub(super) fn conversation_row_bounds(&self) -> Vec<Vec<Bounds<Pixels>>> {
        self.conversation_rows.borrow().clone()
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
            .xsmall()
            .px_2()
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(cx.theme().background.opacity(0.7))
                    .foreground(cx.theme().foreground)
                    .hover(cx.theme().accent)
                    .active(cx.theme().primary.opacity(0.2)),
            )
            .border_color(cx.theme().border)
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
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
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

pub(super) fn render_answer_markdown(id: &str, answer: &str, ui_lang: UiLang) -> AnyElement {
    // gpui-kit 1.0 (gpui-base 1.0) natively supports drag-selection across
    // Markdown table cells, rows, and surrounding blocks inside TextView.
    // Enable horizontal scroll on tables so wide tables in the narrow
    // assistant sidebar remain readable and selectable without clipping.
    let markdown = TextView::markdown(SharedString::from(id.to_string()), answer.to_string())
        .style(gpui_component::text::TextViewStyle::default().table(answer_table_style()))
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .selectable(true);
    let answer_copy = answer.to_string();
    let (copy_selected_label, copy_full_label) = match ui_lang {
        UiLang::Zh => ("复制选中文字", "复制整条回答"),
        UiLang::Es => ("Copiar selección", "Copiar toda la respuesta"),
    };
    div()
        .id(SharedString::from(format!("{id}-surface")))
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .context_menu(move |menu, window, cx| {
            // Capture the selection when the menu opens: clicking a menu row
            // is a new mouse-down and may clear TextView's global selection.
            let selected = TextSelection::selected_text(window, cx).trim().to_string();
            let has_selection = !selected.is_empty();
            let full_answer = answer_copy.clone();
            menu.item(
                PopupMenuItem::new(copy_selected_label)
                    .disabled(!has_selection)
                    .on_click(move |_, _, cx| {
                        if !selected.is_empty() {
                            cx.write_to_clipboard(ClipboardItem::new_string(selected.clone()));
                        }
                    }),
            )
            .item(
                PopupMenuItem::new(copy_full_label).on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(full_answer.clone()));
                }),
            )
        })
        .child(markdown)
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
        conversation: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let primary = cx.theme().primary;
        let primary_foreground = cx.theme().primary_foreground;
        let background = cx.theme().background;
        let foreground = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_foreground = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let accent = cx.theme().accent;
        let danger = cx.theme().danger;
        let mut card = div()
            .id(("assistant-turn", turn.index))
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .when(conversation, |card| {
                card.rounded_xl()
                    .overflow_hidden()
                    .border_1()
                    .border_color(if turn.current {
                        primary.opacity(0.65)
                    } else {
                        border
                    })
                    .when(turn.current, |card| card.border_l_4())
                    .bg(background)
            });
        let turn_badge = |badge_current: bool| {
            div()
                .flex_none()
                .px_2()
                .py_0p5()
                .rounded_md()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .bg(if badge_current {
                    primary
                } else {
                    foreground.opacity(0.08)
                })
                .text_color(if badge_current {
                    primary_foreground
                } else {
                    foreground
                })
                .child(match self.model.ui_lang {
                    UiLang::Zh => format!("问 {}", turn.turn_number),
                    UiLang::Es => format!("P {}", turn.turn_number),
                })
        };
        if let Some(question) = turn.question {
            let expanded = self.model.expanded_turn == Some(turn.index);
            let label: SharedString = match self.model.ui_lang {
                UiLang::Zh => {
                    if expanded {
                        "收起 ▴".into()
                    } else if turn.references.is_empty() {
                        "展开 ▾".into()
                    } else {
                        format!("引用 · {} ▾", turn.references.len()).into()
                    }
                }
                UiLang::Es => {
                    if expanded {
                        "Cerrar ▴".into()
                    } else if turn.references.is_empty() {
                        "Abrir ▾".into()
                    } else {
                        format!("Referencias · {} ▾", turn.references.len()).into()
                    }
                }
            };
            let mut header = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .when(conversation, |header| {
                    header
                        .px_3p5()
                        .py_2p5()
                        .bg(if turn.current {
                            accent.opacity(0.75)
                        } else {
                            muted
                        })
                        .border_b_1()
                        .border_color(border)
                })
                .when(!conversation, |header| {
                    header
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(if turn.current {
                            accent.opacity(0.75)
                        } else {
                            muted.opacity(0.65)
                        })
                        .border_l_2()
                        .border_color(primary.opacity(if turn.current { 0.85 } else { 0.45 }))
                })
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(turn_badge(turn.current))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(foreground)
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
                            .flex_shrink_0(),
                        ),
                );
            if expanded {
                header = header.child(
                    TextView::markdown(("assistant-question", turn.index), question.to_string())
                        .w_full()
                        .min_w_0()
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
        let mut start_left = div().flex().items_center().gap_2().min_w_0();
        if turn.question.is_none() {
            start_left = start_left.child(turn_badge(turn.current));
        }
        let answer_label: SharedString = match (conversation, self.model.ui_lang) {
            (true, UiLang::Zh) => "✦ 回答".into(),
            (true, UiLang::Es) => "✦ Respuesta".into(),
            (false, UiLang::Zh) => if turn.current {
                "✦ 本轮回答"
            } else {
                "✦ Clarora · 回答"
            }
            .into(),
            (false, UiLang::Es) => if turn.current {
                "✦ Respuesta actual"
            } else {
                "✦ Clarora · Respuesta"
            }
            .into(),
        };
        start_left = start_left.child(
            div()
                .px_2()
                .py_0p5()
                .rounded_full()
                .bg(primary.opacity(if conversation && turn.current {
                    0.18
                } else {
                    0.14
                }))
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(primary)
                .child(answer_label),
        );
        let mut start_bar = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .when(conversation, |bar| {
                bar.px_3p5()
                    .pt_3()
                    .pb_2()
                    .border_b_1()
                    .border_color(border.opacity(0.55))
            })
            .when(!conversation, |bar| bar.pt_3().pb_2())
            .child(start_left);
        if !turn.complete {
            let failed = turn.status == "未完成";
            let waiting = turn.status == "等待回复" || turn.status == "暂无回答";
            let (pill_bg, pill_fg) = if failed {
                (danger.opacity(0.14), danger)
            } else if waiting {
                (muted, muted_foreground)
            } else {
                (primary.opacity(0.16), primary)
            };
            start_bar = start_bar.child(
                div()
                    .flex_shrink_0()
                    .px_2()
                    .py_0p5()
                    .rounded_full()
                    .bg(pill_bg)
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pill_fg)
                    .child(format!("● {}", turn.status)),
            );
        }
        card = card.child(start_bar);
        if turn.current && !self.model.reasoning.is_empty() {
            let mut reasoning = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .when(conversation, |v| v.px_3p5().pt_2());
            reasoning = reasoning.child(div().flex().child(self.button(
                "toggle-reasoning",
                if self.model.reasoning_open {
                    "收起思考过程"
                } else {
                    "查看思考过程"
                },
                Action::ToggleReasoning,
                cx,
            )));
            if self.model.reasoning_open {
                reasoning = reasoning.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(muted.opacity(0.65))
                        .border_l_2()
                        .border_color(muted_foreground.opacity(0.45))
                        .child(
                            TextView::markdown("assistant-reasoning", self.model.reasoning.clone())
                                .w_full()
                                .min_w_0()
                                .selectable(true),
                        ),
                );
            }
            card = card.child(reasoning);
        }
        let visible_answer = turn.answer.filter(|s| !s.is_empty());
        let mut actions: Option<AnyElement> = None;
        if let Some(answer) = visible_answer {
            let answer_element = self.answer_view(turn.index, answer);
            #[cfg(debug_assertions)]
            let answer_element = {
                let bounds = self.answer_bounds.clone();
                let by_turn = self.answer_bounds_by_turn.clone();
                let turn_number = turn.turn_number;
                div()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .on_children_prepainted(move |children, _, _| {
                        let captured = children.first().copied();
                        bounds.set(captured);
                        if let Some(captured) = captured {
                            by_turn.borrow_mut().insert(turn_number, captured);
                        }
                    })
                    .child(answer_element)
            };
            let answer_box = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_3()
                .when(conversation, |v| v.px_3p5().py_3())
                .when(!conversation, |v| v.pt_3())
                .child(answer_element);
            card = card.child(answer_box);
            if turn.complete {
                let mut row = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(self.button(
                        format!("copy-answer-{}", turn.index),
                        "复制回答",
                        Action::AssistantCopy(answer.to_string()),
                        cx,
                    ));
                if let Some(answer_index) = turn.answer_index {
                    row = row.child(
                        self.button(
                            format!("extract-skill-answer-{answer_index}"),
                            self.model
                                .ui_lang
                                .text("提炼为 Skill", "Extraer como Skill"),
                            Action::Skill(crate::domains::skills::Command::StartChat(answer_index)),
                            cx,
                        ),
                    );
                }
                actions = Some(row.into_any_element());
            }
        }
        if conversation {
            let end_label: SharedString = if turn.complete {
                match self.model.ui_lang {
                    UiLang::Zh => format!("第 {} 轮结束", turn.turn_number).into(),
                    UiLang::Es => format!("Fin del turno {}", turn.turn_number).into(),
                }
            } else {
                format!("● {}", turn.status).into()
            };
            let failed = turn.status == "未完成";
            let mut footer = div()
                .w_full()
                .min_w_0()
                .px_3p5()
                .py_2()
                .bg(muted.opacity(0.6))
                .border_t_1()
                .border_color(border)
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .text_color(if failed { danger } else { muted_foreground })
                        .child(end_label),
                );
            if let Some(actions) = actions {
                footer = footer.child(actions);
            }
            card = card.child(footer);
        } else if let Some(actions) = actions {
            card = card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .pt_3()
                    .border_t_1()
                    .border_color(border.opacity(0.6))
                    .flex()
                    .justify_end()
                    .child(actions),
            );
        }
        card
    }
    fn answer_view(&self, index: usize, answer: &str) -> AnyElement {
        render_answer_markdown(
            &format!("assistant-answer-{index}"),
            answer,
            self.model.ui_lang,
        )
    }
    fn turn_divider(
        &self,
        turn_number: usize,
        current: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label: SharedString = match self.model.ui_lang {
            UiLang::Zh => {
                if current {
                    format!("第 {} 轮 · 当前", turn_number).into()
                } else {
                    format!("第 {} 轮", turn_number).into()
                }
            }
            UiLang::Es => {
                if current {
                    format!("Turno {} · actual", turn_number).into()
                } else {
                    format!("Turno {}", turn_number).into()
                }
            }
        };
        let line = if current {
            cx.theme().primary.opacity(0.3)
        } else {
            cx.theme().border
        };
        div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .pt_1()
            .pb_3()
            .child(div().flex_1().h(px(1.)).bg(line))
            .child(
                div()
                    .px_2p5()
                    .py_0p5()
                    .rounded_full()
                    .bg(cx.theme().background)
                    .border_1()
                    .border_color(if current {
                        cx.theme().primary.opacity(0.55)
                    } else {
                        cx.theme().border
                    })
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if current {
                        cx.theme().primary
                    } else {
                        cx.theme().muted_foreground
                    })
                    .child(label),
            )
            .child(div().flex_1().h(px(1.)).bg(line))
            .into_any_element()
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
            "本轮回答"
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
        conversation: bool,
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
                    conversation,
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
                    conversation,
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
        {
            self.builds.set(self.builds.get().saturating_add(1));
            self.answer_bounds.set(None);
            self.answer_bounds_by_turn.borrow_mut().clear();
            self.conversation_rows.borrow_mut().clear();
        }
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
                .min_w_0()
                .min_h_0()
                .bg(design::canvas(cx))
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(
                    list(
                        list_state,
                        cx.processor(move |this, row_idx: usize, window, cx| {
                            let Some(&entry) = this.turns.get(row_idx) else {
                                return div().into_any_element();
                            };
                            let turn_number = row_idx + 1;
                            let current = match entry {
                                TurnEntry::Message { index, .. } => index == latest,
                                TurnEntry::Pending => true,
                            };
                            let mut row = div()
                                .w_full()
                                .min_w_0()
                                .px_3()
                                .when(row_idx == 0, |v| v.pt_3())
                                .pb_4();
                            if row_idx > 0 {
                                row = row.child(this.turn_divider(turn_number, current, cx));
                            }
                            let row = row.child(this.render_turn_entry(
                                entry,
                                turn_number,
                                latest,
                                true,
                                window,
                                cx,
                            ));
                            #[cfg(debug_assertions)]
                            let row = {
                                let rows = this.conversation_rows.clone();
                                row.on_children_prepainted(move |children, _, _| {
                                    let mut rows = rows.borrow_mut();
                                    if rows.len() <= row_idx {
                                        rows.resize(row_idx + 1, Vec::new());
                                    }
                                    rows[row_idx] = children;
                                })
                            };
                            row.into_any_element()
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
                history = history.child(self.render_turn_entry(
                    entry,
                    turn_number,
                    latest,
                    false,
                    window,
                    cx,
                ));
            }
            history.into_any_element()
        };
        let total_turns = self.turns.len().max(1);
        let view_summary: SharedString = if self.show_conversation {
            match self.model.ui_lang {
                UiLang::Zh => format!("共 {} 轮", total_turns).into(),
                UiLang::Es => format!("{} turnos", total_turns).into(),
            }
        } else {
            match self.model.ui_lang {
                UiLang::Zh => format!("第 {} / {} 轮", total_turns, total_turns).into(),
                UiLang::Es => format!("Turno {} / {}", total_turns, total_turns).into(),
            }
        };
        let mode_buttons = div()
            .flex()
            .items_center()
            .gap_2()
            .child(self.view_button(false, cx))
            .child(self.view_button(true, cx));
        #[cfg(debug_assertions)]
        let mode_buttons = {
            let bounds = self.mode_bounds.clone();
            mode_buttons.on_children_prepainted(move |children, _, _| {
                bounds.set(children.try_into().ok());
            })
        };
        let controls = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px_4()
            .py_2()
            .bg(cx.theme().muted)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(mode_buttons)
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(view_summary),
            );
        div()
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .when(!empty, |v| v.child(controls))
            .child(body)
    }
}
