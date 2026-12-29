//! A cached history viewport. Typing in the independent composer must not rebuild Markdown.
use super::*;
use clarora_gpui::assistant::{self, ComparisonSide, Reference};
use gpui_component::text::TextViewState;
use gpui_kit::base::TextSelection;
#[cfg(feature = "probes")]
use std::cell::Cell;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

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
    comparison: Option<assistant::ComparisonRun>,
    failed_comparison: Option<assistant::ComparisonRun>,
    comparison_reasoning: std::collections::BTreeSet<(usize, ComparisonSide)>,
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
            comparison: app.chat.comparison.clone(),
            failed_comparison: app.assistant.failed_comparison.clone(),
            comparison_reasoning: app.assistant.comparison_reasoning.clone(),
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
            && self.comparison == app.chat.comparison
            && self.failed_comparison == app.assistant.failed_comparison
            && self.comparison_reasoning == app.assistant.comparison_reasoning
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
const TOC_WIDE_MIN: f32 = 650.;
const TOC_RAIL_MIN: f32 = 460.;

/// Strip legacy embedded quote blocks and template placeholders before using a
/// user question as a navigation title. Only the first non-empty line is kept.
fn question_title(raw: Option<&str>, turn_number: usize, ui_lang: UiLang) -> (String, bool, bool) {
    let fallback = |lang| match lang {
        UiLang::Zh => format!("第 {turn_number} 轮"),
        UiLang::Es => format!("Turno {turn_number}"),
    };
    let Some(raw) = raw else {
        return (fallback(ui_lang), false, false);
    };
    let mut text = String::new();
    let mut rest = raw;
    while let Some(start) = rest.find("<reference") {
        text.push_str(&rest[..start]);
        let after = &rest[start..];
        if let Some(end) = after.find("</reference>") {
            rest = &after[end + "</reference>".len()..];
        } else {
            rest = "";
            break;
        }
    }
    text.push_str(rest);
    let mut placeholder = false;
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| {
            if line.is_empty() || line.starts_with("</reference") {
                return false;
            }
            if line.contains("{selection}") || (line.starts_with("{{") && line.ends_with("}}")) {
                placeholder = true;
                return false;
            }
            true
        })
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if line.is_empty() {
        (fallback(ui_lang), true, placeholder)
    } else {
        (line, true, placeholder)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TocMode {
    None,
    Wide,
    Rail,
    Popup,
}
impl TocMode {
    fn from_width(width: f32) -> Self {
        if width >= TOC_WIDE_MIN {
            Self::Wide
        } else if width >= TOC_RAIL_MIN {
            Self::Rail
        } else {
            Self::Popup
        }
    }
    fn code(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Wide => 1,
            Self::Rail => 2,
            Self::Popup => 3,
        }
    }
}
struct TocEntry {
    title: String,
    has_question: bool,
    generating: bool,
    failed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum AnswerKey {
    Message(usize),
    MessageSide(usize, ComparisonSide),
    Pending,
    PendingSide(ComparisonSide),
}

struct CachedAnswer {
    state: Entity<TextViewState>,
    text_ptr: usize,
    text_len: usize,
    _observed: Subscription,
}

fn pending_comparison(model: &Model) -> Option<&assistant::ComparisonRun> {
    model.pending.as_ref()?;
    if !model.error.is_empty() {
        model.failed_comparison.as_ref()
    } else {
        model.comparison.as_ref()
    }
}

/// Answer text keys for one turn. Comparison turns cache each column
/// separately so partial Markdown never replaces the other model's answer.
fn answer_entries_for_turn(model: &Model, entry: TurnEntry) -> Vec<(AnswerKey, &str)> {
    match entry {
        TurnEntry::Message { index, paired } => {
            let Some(message) = model.history.get(index) else {
                return Vec::new();
            };
            let user = message["role"] == "user";
            let (answer_index, answer) = if paired {
                let Some(answer) = model.history.get(index + 1) else {
                    return Vec::new();
                };
                (index + 1, answer)
            } else if !user {
                (index, message)
            } else {
                return Vec::new();
            };
            if answer.get("comparison").is_some_and(Value::is_object) {
                let mut entries = Vec::new();
                for side in ComparisonSide::ALL {
                    if let Some(content) = answer["comparison"][side.key()]["content"].as_str()
                        && !content.is_empty()
                    {
                        entries.push((AnswerKey::MessageSide(answer_index, side), content));
                    }
                }
                if !entries.is_empty() {
                    return entries;
                }
            }
            let Some(text) = answer["content"].as_str().filter(|text| !text.is_empty()) else {
                return Vec::new();
            };
            vec![(AnswerKey::Message(answer_index), text)]
        }
        TurnEntry::Pending => {
            if let Some(run) = pending_comparison(model) {
                let mut entries = Vec::new();
                for side in ComparisonSide::ALL {
                    let slot = run.side(side);
                    if !slot.content.is_empty() {
                        entries.push((AnswerKey::PendingSide(side), slot.content.as_str()));
                    }
                }
                return entries;
            }
            let answer = if !model.error.is_empty() {
                model.failed_output.as_str()
            } else if model.output.is_empty() {
                ""
            } else {
                model.output.as_str()
            };
            if answer.is_empty() {
                Vec::new()
            } else {
                vec![(AnswerKey::Pending, answer)]
            }
        }
    }
}

fn turn_has_answer_key(model: &Model, entry: TurnEntry, key: AnswerKey) -> bool {
    answer_entries_for_turn(model, entry)
        .iter()
        .any(|(candidate, _)| *candidate == key)
}

fn cached_answer_state(
    states: &mut BTreeMap<AnswerKey, CachedAnswer>,
    key: AnswerKey,
    answer: &str,
    create: bool,
    cx: &mut Context<HistoryView>,
) -> Option<Entity<TextViewState>> {
    let text_ptr = answer.as_ptr() as usize;
    let text_len = answer.len();
    if let Some(cached) = states.get_mut(&key) {
        if cached.text_ptr != text_ptr || cached.text_len != text_len {
            cached
                .state
                .update(cx, |state, cx| state.set_text(answer, cx));
            cached.text_ptr = text_ptr;
            cached.text_len = text_len;
        }
        return Some(cached.state.clone());
    }
    if !create {
        return None;
    }
    let state = cx.new(|cx| TextViewState::markdown(answer, cx));
    let observed = cx.observe(&state, move |this, _, cx| {
        this.answer_state_changed(key, cx);
    });
    states.insert(
        key,
        CachedAnswer {
            state: state.clone(),
            text_ptr,
            text_len,
            _observed: observed,
        },
    );
    Some(state)
}

fn sync_cached_answer_states(
    states: &mut BTreeMap<AnswerKey, CachedAnswer>,
    model: &Model,
    turns: &[TurnEntry],
    cx: &mut Context<HistoryView>,
) {
    let mut live = Vec::new();
    for &entry in turns {
        for (key, answer) in answer_entries_for_turn(model, entry) {
            live.push(key);
            let _ = cached_answer_state(states, key, answer, false, cx);
        }
    }
    states.retain(|key, _| live.contains(key));
}

pub(super) struct HistoryView {
    owner: WeakEntity<AppView>,
    model: Model,
    turns: Vec<TurnEntry>,
    scroll: ScrollHandle,
    conversation_list: ListState,
    show_conversation: bool,
    last_stream_paint: Option<Instant>,
    available_width: f32,
    toc_scroll: ScrollHandle,
    toc_popup_scroll: ScrollHandle,
    toc_hover: Option<usize>,
    toc_popup_open: bool,
    toc_focus: Vec<FocusHandle>,
    toc_toggle_focus: FocusHandle,
    last_toc_reveal: Option<(u8, usize, bool)>,
    pinned_active_turn: Option<usize>,
    pinned_tail: bool,
    tail_padding: Pixels,
    answer_states: BTreeMap<AnswerKey, CachedAnswer>,
    scroll_handler_installed: bool,
    row_bounds: Rc<RefCell<BTreeMap<usize, Bounds<Pixels>>>>,
    #[cfg(feature = "probes")]
    mode_bounds: Rc<Cell<Option<[Bounds<Pixels>; 2]>>>,
    #[cfg(feature = "probes")]
    answer_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    #[cfg(feature = "probes")]
    answer_bounds_by_turn: Rc<RefCell<BTreeMap<usize, Bounds<Pixels>>>>,
    #[cfg(feature = "probes")]
    comparison_bounds: Rc<RefCell<ComparisonBounds>>,
    #[cfg(feature = "probes")]
    conversation_rows: Rc<RefCell<Vec<Vec<Bounds<Pixels>>>>>,
    #[cfg(feature = "probes")]
    builds: Rc<Cell<u64>>,
    #[cfg(feature = "probes")]
    toc_mode: Rc<Cell<u8>>,
    #[cfg(feature = "probes")]
    toc_panel_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    #[cfg(feature = "probes")]
    toc_reading_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    #[cfg(feature = "probes")]
    toc_items: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    #[cfg(feature = "probes")]
    toc_popup_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    #[cfg(feature = "probes")]
    toc_sticky_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    #[cfg(feature = "probes")]
    toc_sticky_visible: Rc<Cell<bool>>,
    #[cfg(feature = "probes")]
    toc_active_turn: Rc<Cell<usize>>,
    #[cfg(feature = "probes")]
    toc_titles: Rc<RefCell<Vec<String>>>,
}
impl HistoryView {
    pub fn new(owner: WeakEntity<AppView>, app: &AppView, cx: &mut Context<Self>) -> Self {
        let model = Model::capture(app);
        let turns = build_turns(&model);
        let conversation_list = app.assistant.conversation_list.clone();
        conversation_list.reset(turns.len());
        let toc_focus = (0..turns.len()).map(|_| cx.focus_handle()).collect();
        Self {
            owner,
            model,
            turns,
            scroll: app.assistant.scroll.clone(),
            conversation_list,
            show_conversation: false,
            last_stream_paint: None,
            available_width: clarora_gpui::assistant::DEFAULT_COLUMN,
            toc_scroll: ScrollHandle::new(),
            toc_popup_scroll: ScrollHandle::new(),
            toc_hover: None,
            toc_popup_open: false,
            toc_focus,
            toc_toggle_focus: cx.focus_handle(),
            last_toc_reveal: None,
            pinned_active_turn: None,
            pinned_tail: false,
            tail_padding: px(0.),
            answer_states: BTreeMap::new(),
            scroll_handler_installed: false,
            row_bounds: Default::default(),
            #[cfg(feature = "probes")]
            mode_bounds: Default::default(),
            #[cfg(feature = "probes")]
            answer_bounds: Default::default(),
            #[cfg(feature = "probes")]
            answer_bounds_by_turn: Default::default(),
            #[cfg(feature = "probes")]
            comparison_bounds: Default::default(),
            #[cfg(feature = "probes")]
            conversation_rows: Default::default(),
            #[cfg(feature = "probes")]
            builds: app.assistant.debug_history_builds.clone(),
            #[cfg(feature = "probes")]
            toc_mode: Default::default(),
            #[cfg(feature = "probes")]
            toc_panel_bounds: Default::default(),
            #[cfg(feature = "probes")]
            toc_reading_bounds: Default::default(),
            #[cfg(feature = "probes")]
            toc_items: Default::default(),
            #[cfg(feature = "probes")]
            toc_popup_bounds: Default::default(),
            #[cfg(feature = "probes")]
            toc_sticky_bounds: Default::default(),
            #[cfg(feature = "probes")]
            toc_sticky_visible: Default::default(),
            #[cfg(feature = "probes")]
            toc_active_turn: Default::default(),
            #[cfg(feature = "probes")]
            toc_titles: Default::default(),
        }
    }
    pub fn set_width(&mut self, width: f32, cx: &mut Context<Self>) {
        let width = width.max(0.);
        if (self.available_width - width).abs() < 0.5 {
            return;
        }
        self.available_width = width;
        self.last_toc_reveal = None;
        self.row_bounds.borrow_mut().clear();
        cx.notify();
    }
    fn ensure_toc_focus(&mut self, cx: &mut Context<Self>) {
        let len = self.turns.len();
        while self.toc_focus.len() < len {
            self.toc_focus.push(cx.focus_handle());
        }
        self.toc_focus.truncate(len);
    }
    fn active_turn_index(&self) -> usize {
        let count = self.turns.len();
        if count == 0 {
            return 0;
        }
        let top = self.conversation_list.logical_scroll_top();
        if let Some(pinned) = self.pinned_active_turn {
            let pinned = pinned.min(count - 1);
            if top.item_ix >= count || top.item_ix == pinned {
                return pinned;
            }
        }
        if top.item_ix < count {
            top.item_ix
        } else {
            count - 1
        }
    }
    fn answer_state_changed(&mut self, key: AnswerKey, cx: &mut Context<Self>) {
        if let Some(row) = self
            .turns
            .iter()
            .position(|entry| turn_has_answer_key(&self.model, *entry, key))
            && row < self.conversation_list.item_count()
        {
            self.conversation_list.remeasure_items(row..row + 1);
        }
        cx.notify();
    }
    fn jump_to_turn(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.turns.is_empty() {
            return;
        }
        let target = index.min(self.turns.len() - 1);
        self.conversation_list.scroll_to(gpui::ListOffset {
            item_ix: target,
            offset_in_item: px(0.),
        });
        self.pinned_active_turn = Some(target);
        self.pinned_tail = target + 1 == self.turns.len();
        self.toc_popup_open = false;
        self.toc_hover = None;
        self.last_toc_reveal = None;
        cx.notify();
    }
    fn conversation_anchor(&self) -> Option<gpui::ListOffset> {
        let top = self.conversation_list.logical_scroll_top();
        let count = self.conversation_list.item_count();
        (top.item_ix < count).then_some(top)
    }
    fn reveal_toc(&self, handle: &ScrollHandle, index: usize, count: usize) {
        const ITEM_HEIGHT: f32 = 40.;
        let view_height = {
            let measured = f32::from(handle.bounds().size.height);
            if measured > 40. { measured } else { 280. }
        };
        let current = -f32::from(handle.offset().y);
        let top = index as f32 * ITEM_HEIGHT;
        let bottom = top + ITEM_HEIGHT;
        let mut target = current;
        if top < current {
            target = top;
        } else if bottom > current + view_height {
            target = bottom - view_height;
        }
        let max = (count as f32 * ITEM_HEIGHT - view_height).max(0.);
        target = target.clamp(0., max);
        if (target - current).abs() > 0.5 {
            handle.set_offset(point(px(0.), px(-target)));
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
            && self.model.failed_output == app.assistant.failed_output
            && self.model.comparison_reasoning == app.assistant.comparison_reasoning;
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
        let session_changed =
            self.model.chat_id != next.chat_id || self.model.context != next.context;
        let new_request =
            !session_changed && next.request.is_some() && self.model.request != next.request;
        let old_len = self.turns.len();
        let new_len = next_turns.len();
        if session_changed {
            self.show_conversation = false;
            self.scroll.set_offset(Point::default());
            self.conversation_list.reset(new_len);
            self.toc_scroll.set_offset(Point::default());
            self.toc_popup_scroll.set_offset(Point::default());
            self.toc_hover = None;
            self.toc_popup_open = false;
            self.last_toc_reveal = None;
            self.pinned_active_turn = None;
            self.pinned_tail = false;
            self.tail_padding = px(0.);
            self.answer_states.clear();
            self.row_bounds.borrow_mut().clear();
            #[cfg(feature = "probes")]
            self.comparison_bounds.borrow_mut().clear();
        } else if new_request {
            self.pinned_active_turn = None;
            self.pinned_tail = false;
            // Same-session new turn: only the single-turn reading view resets
            // to its answer start. The full conversation keeps its logical
            // position (None = GPUI bottom-tail follow; Some = reading anchor).
            if !self.show_conversation {
                self.scroll.set_offset(Point::default());
            }
            if old_len != new_len {
                let anchor = self.conversation_anchor();
                let common = self
                    .turns
                    .iter()
                    .zip(next_turns.iter())
                    .take_while(|(a, b)| a == b)
                    .count();
                self.conversation_list
                    .splice(common..old_len, new_len.saturating_sub(common));
                if let Some(anchor) = anchor {
                    self.conversation_list.scroll_to(anchor);
                }
            }
        } else if old_len != new_len {
            let anchor = self.conversation_anchor();
            let common = self
                .turns
                .iter()
                .zip(next_turns.iter())
                .take_while(|(a, b)| a == b)
                .count();
            self.conversation_list
                .splice(common..old_len, new_len.saturating_sub(common));
            if let Some(anchor) = anchor {
                self.conversation_list.scroll_to(anchor);
            }
        } else if new_len > 0
            && (self.model.output != next.output
                || self.model.reasoning != next.reasoning
                || self.model.reasoning_open != next.reasoning_open
                || self.model.error != next.error
                || self.model.failed_output != next.failed_output
                || self.model.comparison != next.comparison
                || self.model.failed_comparison != next.failed_comparison
                || self.model.comparison_reasoning != next.comparison_reasoning
                || self.model.history != next.history
                || self.model.expanded_turn != next.expanded_turn)
        {
            // Only re-measure the affected turn(s) instead of resetting scroll to the top.
            if self.model.expanded_turn != next.expanded_turn {
                let anchor = self.conversation_anchor();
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
                if touched && let Some(anchor) = anchor {
                    self.conversation_list.scroll_to(anchor);
                }
            } else {
                let anchor = self.conversation_anchor();
                self.conversation_list.splice((new_len - 1)..new_len, 1);
                if let Some(anchor) = anchor {
                    self.conversation_list.scroll_to(anchor);
                }
            }
        }
        self.model = next;
        self.turns = next_turns;
        sync_cached_answer_states(&mut self.answer_states, &self.model, &self.turns, cx);
        self.ensure_toc_focus(cx);
        if self.turns.len() < 2 {
            self.toc_popup_open = false;
            self.toc_hover = None;
        }
        cx.notify();
    }
    #[cfg(feature = "probes")]
    pub(super) fn mode_bounds(&self) -> Option<[Bounds<Pixels>; 2]> {
        self.mode_bounds.get()
    }
    #[cfg(feature = "probes")]
    pub(super) fn answer_bounds(&self) -> Option<Bounds<Pixels>> {
        self.answer_bounds.get()
    }
    #[cfg(feature = "probes")]
    pub(super) fn answer_bounds_for_turn(&self, turn_number: usize) -> Option<Bounds<Pixels>> {
        self.answer_bounds_by_turn
            .borrow()
            .get(&turn_number)
            .copied()
    }
    #[cfg(feature = "probes")]
    pub(super) fn comparison_column_bounds(
        &self,
        turn_number: usize,
    ) -> Option<(Bounds<Pixels>, Bounds<Pixels>)> {
        let bounds = self.comparison_bounds.borrow();
        Some((
            *bounds.get(&(turn_number, 0))?,
            *bounds.get(&(turn_number, 1))?,
        ))
    }
    #[cfg(feature = "probes")]
    pub(super) fn conversation_row_bounds(&self) -> Vec<Vec<Bounds<Pixels>>> {
        self.conversation_rows.borrow().clone()
    }
    #[cfg(feature = "probes")]
    pub(super) fn toc_mode(&self) -> u8 {
        self.toc_mode.get()
    }
    #[cfg(feature = "probes")]
    pub(super) fn toc_titles(&self) -> Vec<String> {
        self.toc_titles.borrow().clone()
    }
    #[cfg(feature = "probes")]
    pub(super) fn toc_panel_bounds(&self) -> Option<Bounds<Pixels>> {
        self.toc_panel_bounds.get()
    }
    #[cfg(feature = "probes")]
    pub(super) fn toc_reading_bounds(&self) -> Option<Bounds<Pixels>> {
        self.toc_reading_bounds.get()
    }
    #[cfg(feature = "probes")]
    pub(super) fn toc_item_bounds(&self) -> Vec<Bounds<Pixels>> {
        self.toc_items.borrow().clone()
    }
    #[cfg(feature = "probes")]
    pub(super) fn toc_popup_bounds(&self) -> Option<Bounds<Pixels>> {
        self.toc_popup_bounds.get()
    }
    #[cfg(feature = "probes")]
    pub(super) fn toc_sticky_bounds(&self) -> Option<Bounds<Pixels>> {
        self.toc_sticky_bounds.get()
    }
    #[cfg(feature = "probes")]
    pub(super) fn toc_sticky_visible(&self) -> bool {
        self.toc_sticky_visible.get()
    }
    #[cfg(feature = "probes")]
    pub(super) fn toc_active_turn(&self) -> usize {
        self.toc_active_turn.get()
    }
    #[cfg(feature = "probes")]
    pub(super) fn toc_popup_open(&self) -> bool {
        self.toc_popup_open
    }
    fn extract_skill_button(&self, answer_index: usize, cx: &Context<Self>) -> Button {
        let owner = self.owner.clone();
        let label = self
            .model
            .ui_lang
            .text("提炼为 Skill", "Extraer como Skill");
        let fill = design::skill_accent(cx);
        let ink: Hsla = if cx.theme().is_dark() {
            rgb(0x261137).into()
        } else {
            rgb(0xffffff).into()
        };
        Button::new(SharedString::from(format!(
            "extract-skill-answer-{answer_index}"
        )))
        .accessibility_label(label)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(fill)
                .foreground(ink)
                .hover(fill.blend(ink.opacity(0.10)))
                .active(fill.blend(ink.opacity(0.17))),
        )
        // The custom variant tints its idle fill. Keep the text on solid purple.
        .bg(fill)
        .h(px(36.))
        .px_4()
        .rounded_lg()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_color(ink)
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.))
                .child(div().text_size(px(18.)).child("✦"))
                .child(label),
        )
        .on_click(move |_, window, cx| {
            let _ = owner.update(cx, |app, cx| {
                app.handle(
                    Action::Skill(crate::domains::skills::Command::StartChat(answer_index)),
                    window,
                    cx,
                )
            });
        })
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
    let markdown = TextView::markdown(SharedString::from(id.to_string()), answer.to_string());
    answer_markdown_surface(id, answer, ui_lang, markdown)
}

fn render_cached_answer_markdown(
    id: &str,
    answer: &str,
    ui_lang: UiLang,
    state: &Entity<TextViewState>,
) -> AnyElement {
    answer_markdown_surface(id, answer, ui_lang, TextView::new(state))
}

fn answer_markdown_surface(
    id: &str,
    answer: &str,
    ui_lang: UiLang,
    markdown: TextView,
) -> AnyElement {
    // gpui-kit 1.0 (gpui-base 1.0) natively supports drag-selection across
    // Markdown table cells, rows, and surrounding blocks inside TextView.
    // Enable horizontal scroll on tables so wide tables in the narrow
    // assistant sidebar remain readable and selectable without clipping.
    let markdown = markdown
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SideStatus {
    Waiting,
    Streaming,
    Saving,
    Complete,
    Failed,
    Cancelled,
}
impl SideStatus {
    fn label(self, ui: UiLang) -> &'static str {
        match (self, ui) {
            (Self::Waiting, UiLang::Zh) => "等待回复",
            (Self::Waiting, UiLang::Es) => "Esperando",
            (Self::Streaming, UiLang::Zh) => "正在回答…",
            (Self::Streaming, UiLang::Es) => "Respondiendo…",
            (Self::Saving, UiLang::Zh) => "正在保存…",
            (Self::Saving, UiLang::Es) => "Guardando…",
            (Self::Complete, UiLang::Zh) => "已完成",
            (Self::Complete, UiLang::Es) => "Completado",
            (Self::Failed, UiLang::Zh) => "失败",
            (Self::Failed, UiLang::Es) => "Error",
            (Self::Cancelled, UiLang::Zh) => "已取消",
            (Self::Cancelled, UiLang::Es) => "Cancelado",
        }
    }
    fn incomplete(self) -> bool {
        matches!(self, Self::Waiting | Self::Streaming | Self::Saving)
    }
}

struct ComparisonSideRender<'a> {
    side: ComparisonSide,
    model: &'a assistant::ComparisonModel,
    content: &'a str,
    reasoning: &'a str,
    error: &'a str,
    status: SideStatus,
    answer_key: Option<AnswerKey>,
}

struct ComparisonRender<'a> {
    primary: Option<ComparisonSide>,
    sides: [ComparisonSideRender<'a>; 2],
    allow_switch: bool,
    persisted: bool,
}

fn saved_comparison_render<'a>(
    comparison: &'a assistant::Comparison,
    answer_index: usize,
    allow_switch: bool,
) -> ComparisonRender<'a> {
    let render_side = |side: ComparisonSide| {
        let entry = comparison.entry(side);
        let status = if !entry.error.is_empty() {
            SideStatus::Failed
        } else if entry.content.is_empty() {
            SideStatus::Waiting
        } else {
            SideStatus::Complete
        };
        ComparisonSideRender {
            side,
            model: &entry.model,
            content: &entry.content,
            reasoning: &entry.reasoning,
            error: &entry.error,
            status,
            answer_key: (!entry.content.is_empty())
                .then_some(AnswerKey::MessageSide(answer_index, side)),
        }
    };
    ComparisonRender {
        primary: Some(comparison.primary),
        sides: [
            render_side(ComparisonSide::A),
            render_side(ComparisonSide::B),
        ],
        allow_switch,
        persisted: true,
    }
}

fn pending_comparison_render<'a>(
    model: &'a Model,
    run: &'a assistant::ComparisonRun,
) -> ComparisonRender<'a> {
    let top_failed = !model.error.is_empty();
    let running = model.running;
    let render_side = |side: ComparisonSide| {
        let slot = run.side(side);
        let status = if !slot.error.is_empty() {
            if slot.error == "已取消" {
                SideStatus::Cancelled
            } else {
                SideStatus::Failed
            }
        } else if slot.finished {
            if slot.content.is_empty() {
                SideStatus::Waiting
            } else {
                SideStatus::Complete
            }
        } else if running {
            if slot.content.is_empty() {
                SideStatus::Waiting
            } else {
                SideStatus::Streaming
            }
        } else if top_failed {
            SideStatus::Failed
        } else if slot.content.is_empty() {
            SideStatus::Waiting
        } else {
            SideStatus::Saving
        };
        ComparisonSideRender {
            side,
            model: &slot.model,
            content: &slot.content,
            reasoning: &slot.reasoning,
            error: &slot.error,
            status,
            answer_key: (!slot.content.is_empty()).then_some(AnswerKey::PendingSide(side)),
        }
    };
    let preferred = run.preferred_primary();
    ComparisonRender {
        primary: (!run.side(preferred).failed()).then_some(preferred),
        sides: [
            render_side(ComparisonSide::A),
            render_side(ComparisonSide::B),
        ],
        allow_switch: false,
        persisted: false,
    }
}

#[cfg(feature = "probes")]
type ComparisonBounds = BTreeMap<(usize, u8), Bounds<Pixels>>;

struct Turn<'a> {
    index: usize,
    turn_number: usize,
    answer_index: Option<usize>,
    answer_key: Option<AnswerKey>,
    question: Option<&'a str>,
    references: Vec<Reference>,
    answer: Option<&'a str>,
    comparison: Option<ComparisonRender<'a>>,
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
                        foreground.opacity(0.16)
                    })
                    .when(turn.current, |card| card.border_l_4())
                    .shadow_sm()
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
        let ui = self.model.ui_lang;
        card = card.child(start_bar);
        if turn.current && turn.comparison.is_none() && !self.model.reasoning.is_empty() {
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
        if let Some(comparison) = &turn.comparison {
            let side_by_side = self.available_width >= assistant::COMPARISON_MIN_WIDTH;
            let mut columns = div()
                .w_full()
                .min_w_0()
                .flex()
                .gap_3()
                .when(side_by_side, |v| v.flex_row().items_start())
                .when(!side_by_side, |v| v.flex_col());
            for side in &comparison.sides {
                let is_primary = comparison.primary == Some(side.side);
                let mut column = div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(if is_primary && side.error.is_empty() {
                        primary.opacity(0.5)
                    } else {
                        border
                    })
                    .bg(if is_primary {
                        primary.opacity(0.04)
                    } else {
                        background
                    });
                let title = side.model.title();
                let subtitle = side.model.name.trim();
                let mut head = div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .flex_none()
                            .px_1p5()
                            .py_0p5()
                            .rounded_md()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .bg(primary.opacity(0.14))
                            .text_color(primary)
                            .child(side.side.label()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(foreground)
                                    .truncate()
                                    .child(title.clone()),
                            )
                            .when(!subtitle.is_empty() && subtitle != title.trim(), |v| {
                                v.child(
                                    div()
                                        .text_xs()
                                        .text_color(muted_foreground)
                                        .truncate()
                                        .child(subtitle.to_string()),
                                )
                            }),
                    );
                if is_primary {
                    head = head.child(
                        div()
                            .flex_none()
                            .px_1p5()
                            .py_0p5()
                            .rounded_full()
                            .bg(primary.opacity(0.16))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(primary)
                            .child(ui.text("主回答", "Principal")),
                    );
                }
                let (pill_bg, pill_fg) = match side.status {
                    SideStatus::Failed | SideStatus::Cancelled => (danger.opacity(0.14), danger),
                    SideStatus::Complete => (primary.opacity(0.16), primary),
                    SideStatus::Waiting => (muted, muted_foreground),
                    SideStatus::Streaming | SideStatus::Saving => (primary.opacity(0.12), primary),
                };
                head = head.child(
                    div()
                        .flex_none()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(pill_bg)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pill_fg)
                        .child(format!("● {}", side.status.label(ui))),
                );
                column = column.child(head);
                if !side.error.is_empty() {
                    let detail = side.error.split("\n诊断：").next().unwrap_or(side.error);
                    column = column.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .p_2()
                            .rounded_md()
                            .bg(danger.opacity(0.08))
                            .text_xs()
                            .text_color(danger)
                            .child(detail.to_string()),
                    );
                }
                if turn.current && !side.reasoning.is_empty() {
                    let open = self
                        .model
                        .comparison_reasoning
                        .contains(&(turn.index, side.side));
                    column = column.child(self.button(
                        format!("comparison-reasoning-{}-{}", turn.index, side.side.key()),
                        if open {
                            "收起思考过程"
                        } else {
                            "查看思考过程"
                        },
                        Action::AssistantComparisonReasoning(turn.index, side.side),
                        cx,
                    ));
                    if open {
                        column = column.child(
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
                                    TextView::markdown(
                                        SharedString::from(format!(
                                            "assistant-comparison-reasoning-{}-{}",
                                            turn.index,
                                            side.side.key()
                                        )),
                                        side.reasoning.to_string(),
                                    )
                                    .w_full()
                                    .min_w_0()
                                    .selectable(true),
                                ),
                        );
                    }
                }
                if !side.content.is_empty() {
                    let id = format!("assistant-answer-{}-{}", turn.index, side.side.key());
                    let answer_element =
                        self.answer_view_with_key(&id, side.answer_key, side.content);
                    column = column.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(answer_element),
                    );
                }
                if !side.content.is_empty() || !side.error.is_empty() {
                    let mut row = div().flex().flex_wrap().items_center().gap_2();
                    if !side.content.is_empty() {
                        row = row.child(self.button(
                            format!("copy-comparison-{}-{}", turn.index, side.side.key()),
                            ui.text("复制", "Copiar"),
                            Action::AssistantCopy(side.content.to_string()),
                            cx,
                        ));
                    }
                    if comparison.persisted
                        && side.error.is_empty()
                        && !side.content.trim().is_empty()
                        && let Some(answer_index) = turn.answer_index
                    {
                        row = row.child(self.button(
                            format!("save-comparison-{}-{}", turn.index, side.side.key()),
                            ui.text("存为问答卡", "Guardar tarjeta"),
                            Action::SaveComparisonAnswer(answer_index, side.side),
                            cx,
                        ));
                    }
                    if !side.error.is_empty() {
                        row = row.child(self.button(
                            format!("copy-comparison-error-{}-{}", turn.index, side.side.key()),
                            ui.text("复制错误", "Copiar error"),
                            Action::AssistantCopy(side.error.to_string()),
                            cx,
                        ));
                    }
                    column = column.child(row);
                }
                let wrapper = if side_by_side {
                    div().flex_1().min_w_0()
                } else {
                    div().w_full().min_w_0()
                };
                #[cfg(feature = "probes")]
                let wrapper = {
                    let bounds = self.comparison_bounds.clone();
                    let turn_number = turn.turn_number;
                    let side_index = side.side.index();
                    wrapper.on_children_prepainted(move |children, _, _| {
                        if let Some(found) = children.first().copied() {
                            bounds.borrow_mut().insert((turn_number, side_index), found);
                        }
                    })
                };
                columns = columns.child(wrapper.child(column));
            }
            let comparison_box = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_3()
                .when(conversation, |v| v.px_3p5().py_3())
                .when(!conversation, |v| v.pt_3())
                .child(columns);
            card = card.child(comparison_box);
            if turn.complete && comparison.persisted {
                let mut row = div().min_w_0().flex().flex_wrap().items_center().gap_2();
                if comparison.allow_switch
                    && let Some(answer_index) = turn.answer_index
                {
                    row = row.child(
                        div()
                            .text_xs()
                            .text_color(muted_foreground)
                            .child(ui.text("下一轮主回答：", "Principal siguiente:")),
                    );
                    for side in &comparison.sides {
                        let selectable = side.error.is_empty() && !side.content.trim().is_empty();
                        let selected = comparison.primary == Some(side.side);
                        let label = format!(
                            "{}{} · {}",
                            if selected { "✓ " } else { "" },
                            side.side.label(),
                            crate::ui::chip_label(&side.model.title())
                        );
                        let button = self
                            .button(
                                format!("comparison-primary-{}-{}", turn.index, side.side.key()),
                                label,
                                Action::AssistantComparisonPrimary(answer_index, side.side),
                                cx,
                            )
                            .disabled(!selectable);
                        row = row.child(if selected { button.primary() } else { button });
                    }
                }
                if let Some(answer_index) = turn.answer_index {
                    row = row.child(self.extract_skill_button(answer_index, cx));
                }
                actions = Some(row.into_any_element());
            }
        } else if let Some(answer) = visible_answer {
            let answer_element = self.answer_view(turn.index, turn.answer_key, answer);
            #[cfg(feature = "probes")]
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
                let owner = self.owner.clone();
                let text = answer.to_string();
                let copy = Button::new(SharedString::from(format!("copy-answer-{}", turn.index)))
                    .label(self.model.ui_lang.text("复制回答", "Copiar respuesta"))
                    .icon(Icon::default().path("ui/copy.svg"))
                    .small()
                    .ghost()
                    .h(px(32.))
                    .on_click(move |_, window, cx| {
                        let _ = owner.update(cx, |app, cx| {
                            app.handle(Action::AssistantCopy(text.clone()), window, cx);
                        });
                    });
                let mut row = div()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .items_center()
                    .gap_2()
                    .child(copy);
                if let Some(answer_index) = turn.answer_index {
                    row = row.child(self.extract_skill_button(answer_index, cx));
                }
                actions = Some(row.into_any_element());
            }
        }
        if conversation {
            let failed = turn.status == "未完成";
            let mut footer = div()
                .w_full()
                .min_w_0()
                .px_3p5()
                .py_2p5()
                .bg(muted.opacity(0.75))
                .border_t_1()
                .border_color(border)
                .flex()
                .flex_wrap()
                .items_center()
                .when(turn.complete, |footer| footer.justify_end())
                .when(!turn.complete, |footer| footer.justify_between())
                .gap_2p5();
            if !turn.complete {
                footer = footer.child(
                    div()
                        .text_xs()
                        .text_color(if failed { danger } else { muted_foreground })
                        .child(format!("● {}", turn.status)),
                );
            }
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
    fn answer_view(&self, index: usize, key: Option<AnswerKey>, answer: &str) -> AnyElement {
        self.answer_view_with_key(&format!("assistant-answer-{index}"), key, answer)
    }
    fn answer_view_with_key(&self, id: &str, key: Option<AnswerKey>, answer: &str) -> AnyElement {
        match key.and_then(|key| self.answer_states.get(&key)) {
            Some(cached) => {
                render_cached_answer_markdown(id, answer, self.model.ui_lang, &cached.state)
            }
            None => render_answer_markdown(id, answer, self.model.ui_lang),
        }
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
                    let was_conversation = this.show_conversation;
                    this.show_conversation = conversation;
                    this.sync(app, cx);
                    if !this.show_conversation {
                        this.scroll.set_offset(Point::default());
                    } else if !was_conversation {
                        this.last_toc_reveal = None;
                    }
                    cx.notify();
                });
            });
        })
    }

    fn toc_item(
        &self,
        index: usize,
        entry: &TocEntry,
        active: bool,
        mode: TocMode,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let generating = entry.generating;
        let failed = entry.failed;
        let ui_lang = self.model.ui_lang;
        let primary = cx.theme().primary;
        let foreground = cx.theme().foreground;
        let muted_foreground = cx.theme().muted_foreground;
        let accent = cx.theme().accent;
        let border = cx.theme().border;
        let focus = self.toc_focus.get(index).cloned();
        let focused = focus
            .as_ref()
            .is_some_and(|handle| handle.is_focused(window));
        let hovered = self.toc_hover == Some(index) || focused;
        let entity = cx.entity().downgrade();
        let hover_entity = entity.clone();
        let click = cx.listener(move |this, _: &ClickEvent, _window, cx| {
            this.jump_to_turn(index, cx);
        });
        let key = cx.listener(move |this, event: &KeyDownEvent, _window, cx| {
            match event.keystroke.key.as_str() {
                "enter" | "space" => {
                    this.jump_to_turn(index, cx);
                    cx.stop_propagation();
                }
                "escape" if this.toc_popup_open => {
                    this.toc_popup_open = false;
                    cx.notify();
                    cx.stop_propagation();
                }
                _ => {}
            }
        });
        let hover = move |is_hovered: &bool, _window: &mut Window, cx: &mut App| {
            let _ = hover_entity.update(cx, |this, cx| {
                let next = if *is_hovered {
                    Some(index)
                } else if this.toc_hover == Some(index) {
                    None
                } else {
                    this.toc_hover
                };
                if this.toc_hover != next {
                    this.toc_hover = next;
                    cx.notify();
                }
            });
        };
        let mut item = div()
            .id(("assistant-toc-item", index))
            .relative()
            .w_full()
            .h(px(40.))
            .flex()
            .cursor_pointer()
            .bg(if active {
                primary.opacity(0.14)
            } else if hovered {
                accent
            } else {
                transparent_black()
            })
            .when(active, |item| item.border_l_2().border_color(primary))
            .on_hover(hover)
            .on_click(click)
            .on_key_down(key);
        if let Some(focus) = focus {
            item = item
                .track_focus(&focus)
                .tab_index(0)
                .tab_stop(true)
                .focus(|style| style.bg(primary.opacity(0.1)));
        }
        match mode {
            TocMode::Rail => {
                item = item
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_0p5()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if active {
                                FontWeight::BOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active { primary } else { muted_foreground })
                            .child(format!("{}", index + 1)),
                    )
                    .when(failed, |item| {
                        item.child(div().size(px(5.)).rounded_full().bg(cx.theme().danger))
                    })
                    .when(generating && !failed, |item| {
                        item.child(div().size(px(5.)).rounded_full().bg(primary))
                    });
            }
            _ => {
                item = item
                    .items_center()
                    .gap_2()
                    .px_2p5()
                    .child(
                        div()
                            .flex_none()
                            .w(px(20.))
                            .text_xs()
                            .text_center()
                            .font_weight(if active {
                                FontWeight::BOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active { primary } else { muted_foreground })
                            .child(format!("{}", index + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(foreground)
                            .truncate()
                            .child(entry.title.clone()),
                    )
                    .when(failed, |item| {
                        item.child(
                            div()
                                .flex_none()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().danger)
                                .child(match ui_lang {
                                    UiLang::Zh => "未完成",
                                    UiLang::Es => "Sin completar",
                                }),
                        )
                    })
                    .when(generating && !failed, |item| {
                        item.child(div().flex_none().size(px(6.)).rounded_full().bg(primary))
                    });
            }
        }
        let _ = border;
        item.into_any_element()
    }

    fn toc_panel(
        &self,
        mode: TocMode,
        entries: &[TocEntry],
        current: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui_lang = self.model.ui_lang;
        let background = cx.theme().background;
        let border = cx.theme().border;
        let muted_foreground = cx.theme().muted_foreground;
        let width = if mode == TocMode::Wide { 172. } else { 48. };
        let mut inner = div().flex().flex_col().w_full();
        #[cfg(feature = "probes")]
        {
            let items = self.toc_items.clone();
            inner = inner.on_children_prepainted(move |children, _, _| {
                *items.borrow_mut() = children;
            });
        }
        for (index, entry) in entries.iter().enumerate() {
            inner = inner.child(self.toc_item(index, entry, index == current, mode, window, cx));
        }
        let scroll = div()
            .id("assistant-toc-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.toc_scroll)
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(inner);
        let mut panel = div()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(background)
            .border_r_1()
            .border_color(border);
        if mode == TocMode::Wide {
            panel = panel.child(
                div()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted_foreground)
                    .child(match ui_lang {
                        UiLang::Zh => "问题目录",
                        UiLang::Es => "Preguntas",
                    }),
            );
        } else {
            panel = panel.pt_2();
        }
        panel.child(scroll).into_any_element()
    }

    fn toc_popup(
        &self,
        entries: &[TocEntry],
        current: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui_lang = self.model.ui_lang;
        let background = cx.theme().background;
        let border = cx.theme().border;
        let muted_foreground = cx.theme().muted_foreground;
        let mut inner = div().flex().flex_col().w_full();
        #[cfg(feature = "probes")]
        {
            let items = self.toc_items.clone();
            inner = inner.on_children_prepainted(move |children, _, _| {
                *items.borrow_mut() = children;
            });
        }
        for (index, entry) in entries.iter().enumerate() {
            inner = inner.child(self.toc_item(
                index,
                entry,
                index == current,
                TocMode::Popup,
                window,
                cx,
            ));
        }
        let scroll = div()
            .id("assistant-toc-popup-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.toc_popup_scroll)
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(inner);
        div()
            .id("assistant-toc-popup")
            .absolute()
            .top(px(8.))
            .bottom(px(8.))
            .right(px(8.))
            .w(relative(0.94))
            .max_w(px(260.))
            .max_h(px(340.))
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded_lg()
            .bg(background)
            .border_1()
            .border_color(border)
            .shadow_lg()
            .child(
                div()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted_foreground)
                    .child(match ui_lang {
                        UiLang::Zh => "问题目录",
                        UiLang::Es => "Preguntas",
                    }),
            )
            .child(scroll)
            .into_any_element()
    }

    fn pending_status_text(&self) -> SharedString {
        if !self.model.error.is_empty() {
            match self.model.ui_lang {
                UiLang::Zh => "● 未完成".into(),
                UiLang::Es => "● Sin completar".into(),
            }
        } else if self.model.output.is_empty() {
            match self.model.ui_lang {
                UiLang::Zh => "● 等待回复".into(),
                UiLang::Es => "● Esperando".into(),
            }
        } else if self.model.running {
            match self.model.ui_lang {
                UiLang::Zh => "● 正在回答…".into(),
                UiLang::Es => "● Respondiendo…".into(),
            }
        } else {
            match self.model.ui_lang {
                UiLang::Zh => "● 正在保存…".into(),
                UiLang::Es => "● Guardando…".into(),
            }
        }
    }

    fn render_turn_entry(
        &mut self,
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
                let answer_index = if paired {
                    Some(index + 1)
                } else {
                    (!user).then_some(index)
                };
                let answer_key = answer_index.map(AnswerKey::Message);
                if let Some(comparison) = answer.and_then(assistant::Comparison::from_message)
                    && let Some(answer_index) = answer_index
                {
                    let allow_switch = self.model.pending.is_none()
                        && answer_index + 1 == self.model.history.len();
                    let display = saved_comparison_render(&comparison, answer_index, allow_switch);
                    for side in &display.sides {
                        if let Some(key) = side.answer_key {
                            let _ = cached_answer_state(
                                &mut self.answer_states,
                                key,
                                side.content,
                                true,
                                cx,
                            );
                        }
                    }
                    let primary_content = comparison.entry(comparison.primary).content.as_str();
                    return self
                        .turn(
                            Turn {
                                index,
                                turn_number,
                                answer_index: Some(answer_index),
                                answer_key: None,
                                question: user
                                    .then(|| message["content"].as_str().unwrap_or_default()),
                                references,
                                answer: Some(primary_content),
                                comparison: Some(display),
                                status: "已完成",
                                current: index == latest,
                                complete: true,
                            },
                            conversation,
                            window,
                            cx,
                        )
                        .into_any_element();
                }
                if let (Some(key), Some(text)) =
                    (answer_key, answer.and_then(|m| m["content"].as_str()))
                    && !text.is_empty()
                {
                    let _ = cached_answer_state(&mut self.answer_states, key, text, true, cx);
                }
                self.turn(
                    Turn {
                        index,
                        turn_number,
                        answer_index,
                        answer_key,
                        question: user.then(|| message["content"].as_str().unwrap_or_default()),
                        references,
                        answer: answer.and_then(|m| m["content"].as_str()),
                        comparison: None,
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
                if let Some(run) = pending_comparison(&self.model) {
                    let display = pending_comparison_render(&self.model, run);
                    for side in &display.sides {
                        if let Some(key) = side.answer_key {
                            let _ = cached_answer_state(
                                &mut self.answer_states,
                                key,
                                side.content,
                                true,
                                cx,
                            );
                        }
                    }
                    let status: &'static str = if !self.model.error.is_empty() {
                        "未完成"
                    } else if !self.model.running
                        || display.sides.iter().all(|side| !side.status.incomplete())
                    {
                        "正在保存…"
                    } else if display.sides.iter().any(|side| !side.content.is_empty()) {
                        "正在回答…"
                    } else {
                        "等待回复"
                    };
                    return self
                        .turn(
                            Turn {
                                index: end,
                                turn_number,
                                answer_index: None,
                                answer_key: None,
                                question: Some(question),
                                references: references.clone(),
                                answer: None,
                                comparison: Some(display),
                                status,
                                current: true,
                                complete: false,
                            },
                            conversation,
                            window,
                            cx,
                        )
                        .into_any_element();
                }
                let (answer, status) = if !self.model.error.is_empty() {
                    (self.model.failed_output.as_str(), "未完成")
                } else if self.model.output.is_empty() {
                    ("", "等待回复")
                } else if self.model.running {
                    (self.model.output.as_str(), "正在回答…")
                } else {
                    (self.model.output.as_str(), "正在保存…")
                };
                let answer_key = Some(AnswerKey::Pending);
                if !answer.is_empty() {
                    let _ = cached_answer_state(
                        &mut self.answer_states,
                        AnswerKey::Pending,
                        answer,
                        true,
                        cx,
                    );
                }
                self.turn(
                    Turn {
                        index: end,
                        turn_number,
                        answer_index: None,
                        answer_key,
                        question: Some(question),
                        references: references.clone(),
                        answer: Some(answer),
                        comparison: None,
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
        #[cfg(feature = "probes")]
        {
            self.builds.set(self.builds.get().saturating_add(1));
            self.answer_bounds.set(None);
            self.answer_bounds_by_turn.borrow_mut().clear();
            self.comparison_bounds.borrow_mut().clear();
            self.conversation_rows.borrow_mut().clear();
            self.toc_panel_bounds.set(None);
            self.toc_reading_bounds.set(None);
            self.toc_items.borrow_mut().clear();
            self.toc_popup_bounds.set(None);
            self.toc_sticky_bounds.set(None);
            self.toc_sticky_visible.set(false);
            self.toc_mode.set(0);
        }
        self.ensure_toc_focus(cx);
        if !self.scroll_handler_installed {
            self.scroll_handler_installed = true;
            let entity = cx.entity().downgrade();
            self.conversation_list
                .set_scroll_handler(move |event, _window, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        let mut changed = this.pinned_active_turn.take().is_some();
                        if !event.is_scrolled && this.pinned_tail {
                            this.pinned_tail = false;
                            this.tail_padding = px(0.);
                            changed = true;
                        }
                        if changed {
                            cx.notify();
                        }
                    });
                });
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
        let ui_lang = self.model.ui_lang;
        let pending_failed =
            !self.model.error.is_empty() && matches!(self.turns.last(), Some(TurnEntry::Pending));
        let toc_entries: Vec<TocEntry> = self
            .turns
            .iter()
            .enumerate()
            .map(|(index, entry)| match entry {
                TurnEntry::Message {
                    index: message_index,
                    ..
                } => {
                    let message = &self.model.history[*message_index];
                    let user = message["role"] == "user";
                    if user {
                        let (title, _, _) =
                            question_title(message["content"].as_str(), index + 1, ui_lang);
                        TocEntry {
                            title,
                            has_question: true,
                            generating: false,
                            failed: false,
                        }
                    } else {
                        let (title, _, _) = question_title(None, index + 1, ui_lang);
                        TocEntry {
                            title,
                            has_question: false,
                            generating: false,
                            failed: false,
                        }
                    }
                }
                TurnEntry::Pending => {
                    let (title, _, _) = question_title(
                        self.model
                            .pending
                            .as_ref()
                            .map(|(question, _)| question.as_str()),
                        index + 1,
                        ui_lang,
                    );
                    TocEntry {
                        title,
                        has_question: true,
                        generating: !pending_failed,
                        failed: pending_failed,
                    }
                }
            })
            .collect();
        #[cfg(feature = "probes")]
        {
            *self.toc_titles.borrow_mut() = toc_entries
                .iter()
                .map(|entry| entry.title.clone())
                .collect();
        }
        let toc_mode = if !empty && self.show_conversation && self.turns.len() >= 2 {
            TocMode::from_width(self.available_width)
        } else {
            TocMode::None
        };
        #[cfg(feature = "probes")]
        self.toc_mode.set(toc_mode.code());
        let active_turn = self.active_turn_index();
        #[cfg(feature = "probes")]
        self.toc_active_turn.set(active_turn);
        if self.turns.len() < 2 && self.toc_popup_open {
            self.toc_popup_open = false;
        }
        let reveal_key = (toc_mode.code(), active_turn, self.toc_popup_open);
        if self.last_toc_reveal != Some(reveal_key) {
            match toc_mode {
                TocMode::Wide | TocMode::Rail => {
                    self.reveal_toc(&self.toc_scroll, active_turn, self.turns.len());
                    self.last_toc_reveal = Some(reveal_key);
                }
                TocMode::Popup if self.toc_popup_open => {
                    self.reveal_toc(&self.toc_popup_scroll, active_turn, self.turns.len());
                    self.last_toc_reveal = Some(reveal_key);
                }
                _ => {}
            }
        }
        let body: AnyElement = if !empty && self.show_conversation {
            // Virtualized list: only visible turns are laid out, Markdown-shaped,
            // and painted during scrolling, eliminating lag in long conversations.
            let list_state = self.conversation_list.clone();
            let scrollbar_state = self.conversation_list.clone();
            let pin_last = self.pinned_tail && !self.turns.is_empty();
            let tail_padding = if pin_last {
                let viewport = self.conversation_list.viewport_bounds().size.height;
                let last_row = self.turns.len().saturating_sub(1);
                let rem = window.rem_size();
                let last_height = self
                    .conversation_list
                    .bounds_for_item(last_row)
                    .map(|bounds| bounds.size.height)
                    .or_else(|| {
                        self.row_bounds.borrow().get(&last_row).map(|card| {
                            card.size.height
                                + rems(1.25).to_pixels(rem)
                                + if last_row == 0 {
                                    rems(0.75).to_pixels(rem)
                                } else {
                                    px(0.)
                                }
                        })
                    });
                match last_height {
                    Some(last_height) if viewport > px(0.) && last_height > px(0.) => {
                        let needed = (viewport - last_height).max(px(0.));
                        if needed > px(0.) {
                            needed + px(1.)
                        } else {
                            px(0.)
                        }
                    }
                    _ => self.tail_padding,
                }
            } else {
                px(0.)
            };
            self.tail_padding = tail_padding;
            let list_container = div()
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
                            let row = div()
                                .w_full()
                                .min_w_0()
                                .px_3p5()
                                .when(row_idx == 0, |v| v.pt_3())
                                .pb_6()
                                .child(this.render_turn_entry(
                                    entry,
                                    turn_number,
                                    latest,
                                    true,
                                    window,
                                    cx,
                                ));
                            let row_bounds = this.row_bounds.clone();
                            let history_handle = cx.entity().downgrade();
                            #[cfg(feature = "probes")]
                            let conversation_rows = this.conversation_rows.clone();
                            let row = row.on_children_prepainted(move |children, _, cx| {
                                let mut changed = false;
                                if let Some(card) = children.last().copied() {
                                    let mut bounds = row_bounds.borrow_mut();
                                    if bounds.get(&row_idx).copied() != Some(card) {
                                        bounds.insert(row_idx, card);
                                        changed = true;
                                    }
                                }
                                #[cfg(feature = "probes")]
                                {
                                    let mut rows = conversation_rows.borrow_mut();
                                    if rows.len() <= row_idx {
                                        rows.resize(row_idx + 1, Vec::new());
                                    }
                                    rows[row_idx] = children;
                                }
                                if changed {
                                    let _ = history_handle.update(cx, |_, cx| cx.notify());
                                }
                            });
                            row.into_any_element()
                        }),
                    )
                    .size_full()
                    .pr_2()
                    .when(tail_padding > px(0.), |list| list.pb(tail_padding)),
                )
                .child(Scrollbar::vertical(&scrollbar_state).mode(ScrollbarMode::Hover));

            let sticky_visible = if let Some(entry) = toc_entries.get(active_turn) {
                let row = self
                    .conversation_list
                    .bounds_for_item(active_turn)
                    .or_else(|| self.row_bounds.borrow().get(&active_turn).copied());
                let viewport_bounds = self.conversation_list.viewport_bounds();
                row.is_some_and(|row| {
                    viewport_bounds.size.height > px(0.)
                        && row.top()
                            < viewport_bounds.top()
                                - if entry.has_question { px(44.) } else { px(1.) }
                })
            } else {
                false
            };
            #[cfg(feature = "probes")]
            self.toc_sticky_visible.set(sticky_visible);
            let sticky = sticky_visible.then(|| {
                let entry = &toc_entries[active_turn];
                let generating = entry.generating;
                let failed = entry.failed;
                let mut bar = div()
                    .w_full()
                    .h(px(40.))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .bg(cx.theme().background)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .flex_none()
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .bg(cx.theme().foreground.opacity(0.08))
                            .text_color(cx.theme().foreground)
                            .child(match ui_lang {
                                UiLang::Zh => format!("问 {}", active_turn + 1),
                                UiLang::Es => format!("P {}", active_turn + 1),
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().foreground)
                            .truncate()
                            .child(entry.title.clone()),
                    );
                if generating || failed {
                    bar = bar.child(
                        div()
                            .flex_shrink_0()
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .bg(if failed {
                                cx.theme().danger.opacity(0.14)
                            } else {
                                cx.theme().primary.opacity(0.16)
                            })
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if failed {
                                cx.theme().danger
                            } else {
                                cx.theme().primary
                            })
                            .child(self.pending_status_text()),
                    );
                }
                let container = div().absolute().top_0().left_0().right(px(8.));
                #[cfg(feature = "probes")]
                let container = {
                    let bounds = self.toc_sticky_bounds.clone();
                    container.on_children_prepainted(move |children, _, _| {
                        bounds.set(children.first().copied());
                    })
                };
                container.child(bar).into_any_element()
            });
            let popup = (toc_mode == TocMode::Popup && self.toc_popup_open).then(|| {
                let popup = self.toc_popup(&toc_entries, active_turn, window, cx);
                #[cfg(feature = "probes")]
                {
                    let bounds = self.toc_popup_bounds.clone();
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .on_children_prepainted(move |children, _, _| {
                            bounds.set(children.last().copied());
                        })
                        .child(popup)
                        .into_any_element()
                }
                #[cfg(not(feature = "probes"))]
                popup
            });
            let reading = div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(list_container)
                .when_some(sticky, |reading, sticky| reading.child(sticky))
                .when_some(popup, |reading, popup| reading.child(popup));
            let mut conversation = div()
                .relative()
                .flex()
                .flex_row()
                .flex_1()
                .w_full()
                .min_w_0()
                .min_h_0()
                .bg(design::canvas(cx));
            if matches!(toc_mode, TocMode::Wide | TocMode::Rail) {
                let panel = self.toc_panel(toc_mode, &toc_entries, active_turn, window, cx);
                #[cfg(feature = "probes")]
                let panel = {
                    let bounds = self.toc_panel_bounds.clone();
                    div()
                        .flex_shrink_0()
                        .h_full()
                        .on_children_prepainted(move |children, _, _| {
                            bounds.set(children.first().copied());
                        })
                        .child(panel)
                        .into_any_element()
                };
                conversation = conversation.child(panel);
            }
            conversation = conversation.child(reading);
            #[cfg(feature = "probes")]
            let conversation = {
                let panel = self.toc_panel_bounds.clone();
                let reading = self.toc_reading_bounds.clone();
                conversation.on_children_prepainted(move |children, _, _| {
                    let has_panel = matches!(toc_mode, TocMode::Wide | TocMode::Rail);
                    panel.set(if has_panel {
                        children.first().copied()
                    } else {
                        None
                    });
                    reading.set(children.get(usize::from(has_panel)).copied());
                })
            };
            let mut container = conversation;
            if toc_mode == TocMode::Rail {
                let focused = self
                    .toc_focus
                    .iter()
                    .position(|handle| handle.is_focused(window));
                if let Some(reveal) = self.toc_hover.or(focused)
                    && let Some(entry) = toc_entries.get(reveal)
                {
                    let generating = entry.generating;
                    let failed = entry.failed;
                    let mut card = div()
                        .absolute()
                        .left(px(52.))
                        .top(px(8.))
                        .w(px(240.))
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(cx.theme().background)
                        .border_1()
                        .border_color(cx.theme().border)
                        .shadow_md()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().muted_foreground)
                                .child(match ui_lang {
                                    UiLang::Zh => format!("问 {}", reveal + 1),
                                    UiLang::Es => format!("P {}", reveal + 1),
                                }),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().foreground)
                                .child(entry.title.clone()),
                        );
                    if generating || failed {
                        card = card.child(
                            div()
                                .text_xs()
                                .text_color(if failed {
                                    cx.theme().danger
                                } else {
                                    cx.theme().primary
                                })
                                .child(self.pending_status_text()),
                        );
                    }
                    container = container.child(card.into_any_element());
                }
            }
            container.into_any_element()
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
        let popup_mode = !empty
            && self.show_conversation
            && self.turns.len() >= 2
            && self.available_width < TOC_RAIL_MIN;
        let view_summary: SharedString = if self.show_conversation {
            match self.model.ui_lang {
                UiLang::Zh => {
                    if popup_mode {
                        format!("共 {} 轮 ▾", total_turns).into()
                    } else {
                        format!("共 {} 轮", total_turns).into()
                    }
                }
                UiLang::Es => {
                    if popup_mode {
                        format!("{} turnos ▾", total_turns).into()
                    } else {
                        format!("{} turnos", total_turns).into()
                    }
                }
            }
        } else {
            match self.model.ui_lang {
                UiLang::Zh => format!("第 {} / {} 轮", total_turns, total_turns).into(),
                UiLang::Es => format!("Turno {} / {}", total_turns, total_turns).into(),
            }
        };
        let mut summary = div()
            .id("assistant-toc-summary")
            .flex_shrink_0()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(view_summary);
        if popup_mode {
            let toggle_focus = self.toc_toggle_focus.clone();
            let click_focus = toggle_focus.clone();
            summary = summary
                .cursor_pointer()
                .rounded_md()
                .px_2()
                .py_1()
                .track_focus(&toggle_focus)
                .tab_index(0)
                .tab_stop(true)
                .hover(|style| style.bg(cx.theme().accent))
                .focus(|style| style.bg(cx.theme().accent))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    window.focus(&click_focus, cx);
                    this.toc_popup_open = !this.toc_popup_open;
                    this.last_toc_reveal = None;
                    cx.notify();
                }))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                    match event.keystroke.key.as_str() {
                        "enter" | "space" => {
                            this.toc_popup_open = !this.toc_popup_open;
                            this.last_toc_reveal = None;
                            cx.notify();
                            cx.stop_propagation();
                        }
                        "escape" if this.toc_popup_open => {
                            this.toc_popup_open = false;
                            this.last_toc_reveal = None;
                            cx.notify();
                            cx.stop_propagation();
                        }
                        _ => {}
                    }
                }));
        }
        let mode_buttons = div()
            .flex()
            .items_center()
            .gap_2()
            .child(self.view_button(false, cx))
            .child(self.view_button(true, cx));
        #[cfg(feature = "probes")]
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
            .child(summary);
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
