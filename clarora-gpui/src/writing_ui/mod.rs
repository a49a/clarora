//! Writing drafts and corrections live in their own entity so navigation does not discard edits.
use super::{Action, AppView, FeedbackKind};
use crate::gpui_component::{
    ActiveTheme, Disableable, Selectable, Sizable,
    button::*,
    input::{Input, InputEvent, InputState, Paste, Textarea, TextareaState},
    menu::{DropdownMenu, PopupMenuItem},
    text::{TextView, TextViewStyle},
    tooltip::Tooltip,
};
use anyhow::{Result, bail};
use clarora_gpui::{
    data::Library,
    process::{self, Cancel},
    writing::{self, Entry, Review, ReviewMode},
    writing_format,
};
use gpui::{ClipboardItem, prelude::*, *};
use std::{collections::BTreeMap, sync::atomic::Ordering, time::Duration};

pub(super) const BODY_FONT_SIZE: Pixels = px(24.);
pub(super) const BODY_LINE_SPACING: f32 = 1.55;
const EDITOR_HEIGHT: Pixels = px(440.);
const EDITOR_HEADER_HEIGHT: Pixels = px(28.);
const EDITOR_COLUMN_WIDTH: Pixels = px(380.);

#[cfg(all(feature = "probes", target_os = "macos"))]
type ColumnBounds = std::rc::Rc<std::cell::Cell<Option<[Bounds<Pixels>; 2]>>>;

struct CorrectionTask {
    entry_id: String,
    title: String,
    cancel: Cancel,
}

#[derive(Default, Clone, PartialEq, Eq)]
enum GroupFilter {
    #[default]
    All,
    Ungrouped,
    Group(String),
}

#[cfg(all(feature = "probes", target_os = "macos"))]
pub(super) mod paste_probe {
    use super::*;
    use crate::{AppView, diagnostics};
    use anyhow::{Context as _, ensure};
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeHTML};
    use objc2_foundation::NSData;
    use std::path::Path;

    pub(crate) fn prepare(out: &Path) -> Result<Library> {
        let lib = Library::open(out.join("library"))?;
        lib.set_setting("last_page", "writing")?;
        Ok(lib)
    }

    #[derive(Default)]
    pub(crate) struct PasteProbe {
        sent: bool,
        tag_sent: bool,
        tag_removed: bool,
        narrow_requested: bool,
        ink_shown: bool,
        follow_up_opened: bool,
    }

    impl diagnostics::Probe for PasteProbe {
        fn tick(
            &mut self,
            app: &mut AppView,
            window: &mut Window,
            cx: &mut Context<AppView>,
        ) -> Result<bool> {
            let writing = app
                .writing
                .clone()
                .context("writing editor did not mount")?;
            if self.follow_up_opened {
                // The quote opens the assistant but keeps the original
                // collapsed behind the status strip.
                ensure!(app.assistant_open && !app.assistant.expanded);
                let [reference] = app.assistant.references.as_slice() else {
                    anyhow::bail!("expected one pending writing review reference");
                };
                ensure!(
                    reference.text.contains("Earlier submission")
                        && reference.text.contains("原因：Fixture note")
                );
                ensure!(
                    !reference
                        .text
                        .contains("The current draft remains editable.")
                );
                ensure!(
                    app.inputs
                        .textarea(crate::InputKey::Question)
                        .read(cx)
                        .value()
                        .is_empty()
                );
                let persisted: Vec<clarora_gpui::assistant::Reference> =
                    serde_json::from_str(&app.lib.setting("assistant_reference_draft")?)?;
                ensure!(persisted == app.assistant.references);
                writing.update(cx, |view, cx| {
                    let original_id = view.current.id.clone();
                    view.open_group_form(window, cx);
                    view.group_input
                        .update(cx, |input, cx| input.set_value("邮件写作", window, cx));
                    view.create_group(window, cx);
                    let GroupFilter::Group(id) = view.group_filter.clone() else {
                        anyhow::bail!("new writing group was not selected");
                    };
                    ensure!(
                        view.filtered_entries().next().is_none()
                            && view.current.group_id.as_ref() == Some(&id)
                    );
                    view.switch_group(GroupFilter::Ungrouped, window, cx);
                    ensure!(view.current.id == original_id);
                    view.move_to_group(Some(id.clone()), cx);
                    ensure!(
                        view.filtered_entries()
                            .map(|entry| entry.id.as_str())
                            .eq([original_id.as_str()])
                    );
                    let saved =
                        writing::get(&view.lib, &original_id)?.context("moved draft missing")?;
                    ensure!(
                        saved.group_id.as_ref() == Some(&id)
                            && saved.answer == "The current draft remains editable."
                    );
                    view.new_draft(window, cx);
                    ensure!(view.current.group_id.as_ref() == Some(&id));
                    Ok::<_, anyhow::Error>(())
                })?;
                return Ok(true);
            }
            if !self.sent {
                window.resize(size(px(1400.), px(800.)));
                let board = NSPasteboard::pasteboardWithUniqueName();
                board.clearContents();
                let html = b"<h2>Write to Maria</h2><p>Keep <b>these</b> paragraphs.</p><ol><li>Explain</li><li>Ask</li></ol>";
                ensure!(
                    board.setData_forType(Some(&NSData::with_bytes(html)), unsafe {
                        NSPasteboardTypeHTML
                    }),
                    "isolated clipboard rejected HTML"
                );
                writing.update(cx, |view, cx| {
                    view.test_pasteboard = Some(board);
                    view.prompt.update(cx, |input, cx| {
                        input.set_value("replace me 🌱", window, cx);
                        input.focus(window, cx);
                    });
                });
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        window.draw(cx).clear(cx);
                        for key in ["cmd-a", "cmd-v"] {
                            window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
                        }
                    });
                });
                self.sent = true;
                return Ok(false);
            }

            writing.update(cx, |view, cx| {
                let entry = view.edited(cx);
                if self.ink_shown {
                    ensure!(view.show_feedback && view.review_view.show_notes);
                    ensure!(entry.answer == "The current draft remains editable.");
                    view.follow_up_review("fixture-review", window, cx);
                    self.follow_up_opened = true;
                    return Ok(false);
                }
                ensure!(
                    entry.prompt
                        == "## Write to Maria\n\nKeep **these** paragraphs.\n\n1. Explain\n2. Ask",
                    "rich paste produced {:?}",
                    entry.prompt
                );
                ensure!(
                    entry.prompt_markdown && view.prompt_preview && entry.answer.is_empty(),
                    "paste did not open the prompt preview or changed the answer"
                );
                ensure!(!view.save_failed, "{}", view.save_status);
                if view.is_dirty(cx) {
                    return Ok(false);
                }
                let reopened = Library::open(view.lib.root.clone())?;
                let saved =
                    writing::get(&reopened, &entry.id)?.context("pasted draft not saved")?;
                if self.tag_removed {
                    ensure!(saved.tags.is_empty() && view.filtered_entries().next().is_none());
                    ensure!(saved.minimum_words == Some(150));
                    if !self.narrow_requested {
                        self.narrow_requested = true;
                        window.resize(size(px(760.), px(760.)));
                        return Ok(false);
                    }
                    let [left, right] = view
                        .test_column_bounds
                        .get()
                        .context("missing editor bounds")?;
                    let [browser, detail] = view
                        .test_workspace_bounds
                        .get()
                        .context("missing workspace bounds")?;
                    ensure!(
                        browser.origin.x == detail.origin.x && detail.origin.y > browser.bottom(),
                        "narrow workspace did not stack: {browser:?}, {detail:?}"
                    );
                    ensure!(
                        left.origin.x == right.origin.x && right.origin.y > left.bottom(),
                        "narrow editor did not stack: {left:?}, {right:?}"
                    );
                    let answer = "The current draft remains editable.";
                    view.answer
                        .update(cx, |input, cx| input.set_value(answer, window, cx));
                    view.finish_correction(
                        &entry.id,
                        Ok(Review {
                            id: "fixture-review".into(),
                            prompt: entry.prompt.clone(),
                            prompt_markdown: true,
                            answer: "Earlier submission".into(),
                            feedback: "Fixture feedback".into(),
                            minimum_words: Some(150),
                            edits: Some(vec![writing::Revision {
                                original: "Earlier submission".into(),
                                replacement: "Earlier draft".into(),
                                reason: "Fixture note".into(),
                            }]),
                            model: "fixture".into(),
                            created_at: entry.updated_at.clone(),
                        }),
                        cx,
                    );
                    ensure!(!view.show_feedback && view.edited(cx).answer == answer);
                    view.show_feedback(true, cx);
                    ensure!(
                        view.show_feedback
                            && view.current.reviews[0].answer == "Earlier submission"
                    );
                    view.review_view.show_notes = true;
                    self.ink_shown = true;
                    let handle = window.window_handle();
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| window.draw(cx).clear(cx));
                    });
                    return Ok(false);
                }
                view.load_entry(saved, window, cx);
                ensure!(view.prompt_preview && view.edited(cx).prompt == entry.prompt);
                if !self.tag_sent {
                    let [left, right] = view
                        .test_column_bounds
                        .get()
                        .context("missing editor bounds")?;
                    let [browser, detail] = view
                        .test_workspace_bounds
                        .get()
                        .context("missing workspace bounds")?;
                    ensure!(
                        browser.origin.y == detail.origin.y && detail.origin.x > browser.right(),
                        "wide workspace did not split: {browser:?}, {detail:?}"
                    );
                    ensure!(
                        left.origin.y == right.origin.y && right.origin.x > left.right(),
                        "wide editor did not split: {left:?}, {right:?}"
                    );
                    for (label, input) in [("prompt", &view.prompt), ("answer", &view.answer)] {
                        let height = input.update(cx, |input, cx| {
                            input
                                .bounds_for_range(0..0, Bounds::default(), window, cx)
                                .map(|bounds| bounds.size.height)
                        });
                        ensure!(
                            height.is_some_and(|height| (px(36.)..=px(40.)).contains(&height)),
                            "writing {label} editor line height was {height:?}"
                        );
                    }
                    let mut other = Entry::draft();
                    other.prompt = "A different prompt".into();
                    writing::add_tag(&mut other.tags, "TOEFL 阅读")?;
                    writing::save(&reopened, &other)?;
                    view.reload(cx)?;
                    view.minimum_words
                        .update(cx, |input, cx| input.set_value("150", window, cx));
                    view.tag_input.update(cx, |input, cx| {
                        input.set_value(" TOEFL ", window, cx);
                        input.focus(window, cx);
                    });
                    let handle = window.window_handle();
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            window.draw(cx).clear(cx);
                            window.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx);
                        });
                    });
                    self.tag_sent = true;
                    return Ok(false);
                }
                ensure!(entry.tags == ["TOEFL"], "Enter did not save the tag");
                ensure!(
                    entry.minimum_words == Some(150)
                        && view.minimum_words.read(cx).value().as_ref() == "150"
                );
                ensure!(view.correction.is_none(), "Enter started AI correction");
                view.set_tag_filter(Some("toefl".into()), cx);
                ensure!(
                    view.filtered_entries()
                        .map(|e| e.id.as_str())
                        .eq([entry.id.as_str()])
                );
                view.remove_tag("TOEFL", cx);
                self.tag_removed = true;
                Ok(false)
            })
        }

        fn failed(&mut self, _: String) -> Result<()> {
            Ok(())
        }
    }
}

pub(super) struct WritingView {
    lib: Library,
    page_scroll: ScrollHandle,
    owner: WeakEntity<AppView>,
    entries: Vec<Entry>,
    groups: Vec<writing::Group>,
    group_filter: GroupFilter,
    group_id: Option<String>,
    group_input: Entity<InputState>,
    creating_group: bool,
    renaming_group: Option<String>,
    current: Entry,
    title: Entity<InputState>,
    prompt: Entity<TextareaState>,
    prompt_markdown: bool,
    prompt_preview: bool,
    #[cfg(all(feature = "probes", target_os = "macos"))]
    test_pasteboard: Option<objc2::rc::Retained<objc2_app_kit::NSPasteboard>>,
    #[cfg(all(feature = "probes", target_os = "macos"))]
    test_column_bounds: ColumnBounds,
    #[cfg(all(feature = "probes", target_os = "macos"))]
    test_workspace_bounds: ColumnBounds,
    answer: Entity<TextareaState>,
    minimum_words: Entity<InputState>,
    tags: Vec<String>,
    tag_input: Entity<InputState>,
    tag_error: Option<String>,
    tag_filter: Option<String>,
    save_status: String,
    save_failed: bool,
    load_error: Option<String>,
    review_view: ReviewViewState,
    show_feedback: bool,
    delete_confirm: Option<String>,
    correction: Option<CorrectionTask>,
    correction_status: Option<(String, bool)>,
    autosave: Option<Task<()>>,
    correction_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl WritingView {
    pub(super) fn new(
        lib: Library,
        page_scroll: ScrollHandle,
        owner: WeakEntity<AppView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (entries, load_error) = match writing::list(&lib) {
            Ok(entries) => (
                entries.into_iter().map(ordered_history).collect::<Vec<_>>(),
                None,
            ),
            Err(error) => (vec![], Some(format!("读取写作列表失败：{error:#}"))),
        };
        let current = entries.first().cloned().unwrap_or_else(Entry::draft);
        let (groups, load_error) = match writing::list_groups(&lib) {
            Ok(groups) => (groups, load_error),
            Err(error) => (Vec::new(), Some(format!("读取写作分组失败：{error:#}"))),
        };
        let group_input = cx.new(|cx| InputState::new(window, cx).placeholder("分组名称"));
        let title = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("标题（可选，方便查找）");
            state.set_value(current.title.clone(), window, cx);
            state
        });
        let prompt = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .placeholder("保存写作题目、任务要求或评分标准")
                .soft_wrap(true);
            state.set_value(current.prompt.clone(), window, cx);
            state
        });
        let answer = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .placeholder("在这里写下你的作答，支持中文、英文与多行文本")
                .soft_wrap(true);
            state.set_value(current.answer.clone(), window, cx);
            state
        });
        let tag_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("例如：邮件写作、托福"));
        let minimum_words = cx.new(|cx| {
            let mut input = InputState::new(window, cx)
                .placeholder("不设目标")
                .validate(|value, _| {
                    value.bytes().all(|byte| byte.is_ascii_digit())
                        && value
                            .parse::<usize>()
                            .is_ok_and(|count| (1..=writing::MAX_MINIMUM_WORDS).contains(&count))
                });
            input.set_value(
                current
                    .minimum_words
                    .map_or_else(String::new, |count| count.to_string()),
                window,
                cx,
            );
            input
        });
        let mut subscriptions = vec![];
        for input in [&title, &minimum_words] {
            subscriptions.push(cx.subscribe(input, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.changed(cx);
                }
            }));
        }
        for input in [&prompt, &answer] {
            subscriptions.push(cx.subscribe(input, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.changed(cx);
                }
            }));
        }
        subscriptions.push(cx.subscribe_in(
            &group_input,
            window,
            |this, input, event, window, cx| {
                if (this.creating_group || this.renaming_group.is_some())
                    && matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            ..
                        }
                    )
                    && !input.update(cx, |input, cx| {
                        input.marked_text_range(window, cx).is_some()
                    })
                {
                    if this.renaming_group.is_some() {
                        this.rename_group(cx);
                    } else {
                        this.create_group(window, cx);
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &tag_input,
            window,
            |this, input, event, window, cx| match event {
                InputEvent::Change => {
                    this.tag_error = None;
                    cx.notify();
                }
                InputEvent::PressEnter {
                    secondary: false, ..
                } if !input.update(cx, |input, cx| {
                    input.marked_text_range(window, cx).is_some()
                }) =>
                {
                    this.add_tag(window, cx);
                }
                _ => {}
            },
        ));
        let save_status = if entries.is_empty() {
            "输入后自动保存".into()
        } else {
            format!("已保存 · {}", display_time(&current.updated_at))
        };
        Self {
            lib,
            page_scroll,
            owner,
            entries,
            groups,
            group_filter: GroupFilter::All,
            group_id: current.group_id.clone(),
            group_input,
            creating_group: false,
            renaming_group: None,
            review_view: ReviewViewState {
                selected: current.reviews.first().map(|review| review.id.clone()),
                show_submission: false,
                show_notes: false,
            },
            show_feedback: false,
            prompt_markdown: current.prompt_markdown,
            prompt_preview: current.prompt_markdown,
            #[cfg(all(feature = "probes", target_os = "macos"))]
            test_pasteboard: None,
            #[cfg(all(feature = "probes", target_os = "macos"))]
            test_column_bounds: ColumnBounds::default(),
            #[cfg(all(feature = "probes", target_os = "macos"))]
            test_workspace_bounds: ColumnBounds::default(),
            tags: current.tags.clone(),
            current,
            title,
            prompt,
            answer,
            minimum_words,
            tag_input,
            tag_error: None,
            tag_filter: None,
            save_status,
            save_failed: false,
            load_error,
            delete_confirm: None,
            correction: None,
            correction_status: None,
            autosave: None,
            correction_task: None,
            _subscriptions: subscriptions,
        }
    }

    fn edited(&self, cx: &App) -> Entry {
        let mut entry = self.current.clone();
        entry.title = self.title.read(cx).value().to_string();
        entry.prompt = self.prompt.read(cx).value().to_string();
        entry.prompt_markdown = self.prompt_markdown;
        entry.answer = self.answer.read(cx).value().to_string();
        entry.minimum_words = self.minimum_words_value(cx);
        entry.tags.clone_from(&self.tags);
        entry.group_id.clone_from(&self.group_id);
        entry
    }

    fn is_dirty(&self, cx: &App) -> bool {
        self.title.read(cx).value().as_ref() != self.current.title
            || self.prompt.read(cx).value().as_ref() != self.current.prompt
            || self.prompt_markdown != self.current.prompt_markdown
            || self.answer.read(cx).value().as_ref() != self.current.answer
            || self.minimum_words_value(cx) != self.current.minimum_words
            || self.tags != self.current.tags
            || self.group_id != self.current.group_id
    }

    fn minimum_words_value(&self, cx: &App) -> Option<usize> {
        self.minimum_words.read(cx).value().parse().ok()
    }

    fn add_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.tag_input.read(cx).value();
        if name.trim().is_empty() {
            return;
        }
        if !self.edited(cx).has_content() {
            self.tag_error = Some("请先填写题目、标题或作答，再添加标签".into());
            cx.notify();
            return;
        }
        if let Err(error) = writing::add_tag(&mut self.tags, name.as_ref()) {
            self.tag_error = Some(error.to_string());
            cx.notify();
            return;
        }
        self.tag_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.changed(cx);
    }

    fn remove_tag(&mut self, tag: &str, cx: &mut Context<Self>) {
        self.tags.retain(|name| name != tag);
        self.tag_error = None;
        self.changed(cx);
    }

    fn set_tag_filter(&mut self, filter: Option<String>, cx: &mut Context<Self>) {
        self.tag_filter = filter;
        cx.notify();
    }

    fn filtered_entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries
            .iter()
            .filter(|entry| self.in_group(entry))
            .filter(|entry| {
                self.tag_filter.as_ref().is_none_or(|filter| {
                    entry
                        .tags
                        .iter()
                        .any(|tag| tag.eq_ignore_ascii_case(filter))
                })
            })
    }

    fn in_group(&self, entry: &Entry) -> bool {
        match &self.group_filter {
            GroupFilter::All => true,
            GroupFilter::Ungrouped => entry
                .group_id
                .as_ref()
                .is_none_or(|id| !self.groups.iter().any(|group| &group.id == id)),
            GroupFilter::Group(id) => entry.group_id.as_ref() == Some(id),
        }
    }

    fn draft_in_group(&self) -> Entry {
        let mut draft = Entry::draft();
        if let GroupFilter::Group(id) = &self.group_filter {
            draft.group_id = Some(id.clone());
        }
        draft
    }

    fn switch_group(&mut self, filter: GroupFilter, window: &mut Window, cx: &mut Context<Self>) {
        if self.group_filter == filter || self.flush(cx).is_err() {
            return;
        }
        self.group_filter = filter;
        self.tag_filter = None;
        if !self.in_group(&self.current) {
            let entry = self
                .filtered_entries()
                .next()
                .cloned()
                .unwrap_or_else(|| self.draft_in_group());
            self.load_entry(entry, window, cx);
        }
        cx.notify();
    }

    fn move_to_group(&mut self, group: Option<String>, cx: &mut Context<Self>) {
        if self.group_id == group {
            return;
        }
        let previous = std::mem::replace(&mut self.group_id, group);
        if self.flush(cx).is_err() {
            self.group_id = previous;
            return;
        }
        if self.group_filter != GroupFilter::All {
            self.group_filter = self
                .group_id
                .clone()
                .map_or(GroupFilter::Ungrouped, GroupFilter::Group);
            self.tag_filter = None;
        }
        cx.notify();
    }

    fn open_group_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.creating_group = true;
        self.renaming_group = None;
        let date = chrono::Local::now().format("%Y-%-m-%-d").to_string();
        let mut name = date.clone();
        for index in 2.. {
            if !self.groups.iter().any(|group| group.name == name) {
                break;
            }
            name = format!("{date} ({index})");
        }
        self.group_input.update(cx, |input, cx| {
            input.set_value(name, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn open_rename_group_form(
        &mut self,
        group_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self
            .groups
            .iter()
            .find(|group| group.id == group_id)
            .map(|group| group.name.clone())
        else {
            return;
        };
        self.creating_group = false;
        self.renaming_group = Some(group_id);
        self.group_input.update(cx, |input, cx| {
            input.set_value(name, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn rename_group(&mut self, cx: &mut Context<Self>) {
        let Some(group_id) = self.renaming_group.clone() else {
            return;
        };
        match writing::rename_group(
            &self.lib,
            &group_id,
            self.group_input.read(cx).value().as_ref(),
        ) {
            Ok(updated) => {
                if let Some(slot) = self.groups.iter_mut().find(|group| group.id == updated.id) {
                    *slot = updated;
                }
                self.renaming_group = None;
                self.load_error = None;
                cx.notify();
            }
            Err(error) => {
                self.load_error = Some(format!("重命名写作分组失败：{error:#}"));
                cx.notify();
            }
        }
    }

    fn create_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.flush(cx).is_err() {
            return;
        }
        match writing::create_group(&self.lib, self.group_input.read(cx).value().as_ref()) {
            Ok(group) => {
                let filter = GroupFilter::Group(group.id.clone());
                self.groups.insert(0, group);
                self.creating_group = false;
                self.load_error = None;
                self.switch_group(filter, window, cx);
            }
            Err(error) => {
                self.load_error = Some(format!("新建写作分组失败：{error:#}"));
                cx.notify();
            }
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.delete_confirm = None;
        self.autosave.take();
        if self.is_dirty(cx) {
            self.save_status = "尚未保存 · 停止输入后自动保存".into();
            self.save_failed = false;
            self.autosave = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(DRAFT_AUTOSAVE_DELAY).await;
                let _ = this.update(cx, |this, cx| {
                    let _ = this.flush(cx);
                });
            }));
        } else {
            self.save_status = if self.entries.iter().any(|entry| entry.id == self.current.id) {
                format!("已保存 · {}", display_time(&self.current.updated_at))
            } else {
                "输入后自动保存".into()
            };
            self.save_failed = false;
        }
        cx.notify();
    }

    /// The caller can prevent navigation/close when this fails; editor contents stay intact.
    pub(super) fn flush(&mut self, cx: &mut Context<Self>) -> Result<()> {
        self.autosave.take();
        if !self.is_dirty(cx) {
            return Ok(());
        }
        let entry = self.edited(cx);
        if !entry.has_content() && !self.entries.iter().any(|saved| saved.id == entry.id) {
            self.save_status = "输入后自动保存".into();
            self.save_failed = false;
            cx.notify();
            return Ok(());
        }
        match writing::save(&self.lib, &entry) {
            Ok(saved) => {
                let saved = ordered_history(saved);
                self.upsert(saved.clone());
                self.current = saved;
                self.save_status = format!("已保存 · {}", display_time(&self.current.updated_at));
                self.save_failed = false;
                cx.notify();
                Ok(())
            }
            Err(error) => {
                self.save_status = format!("保存失败，内容仍保留在编辑框：{error:#}");
                self.save_failed = true;
                cx.notify();
                Err(error)
            }
        }
    }

    pub(super) fn context_key(&self) -> String {
        self.current.id.clone()
    }

    pub(super) fn reference(&self, cx: &App) -> String {
        let entry = self.edited(cx);
        format!(
            "写作题目：\n{}\n\n我的作答：\n{}",
            entry.prompt, entry.answer
        )
    }

    /// Refresh records and feedback after background writes or a backup restore, without
    /// replacing text the user may still be editing.
    pub(super) fn reload(&mut self, cx: &mut Context<Self>) -> Result<()> {
        match writing::list(&self.lib)
            .and_then(|entries| Ok((entries, writing::list_groups(&self.lib)?)))
        {
            Ok((entries, groups)) => {
                let entries = entries.into_iter().map(ordered_history).collect::<Vec<_>>();
                if let Some(saved) = entries.iter().find(|entry| entry.id == self.current.id) {
                    if saved.title != self.current.title
                        || saved.prompt != self.current.prompt
                        || saved.prompt_markdown != self.current.prompt_markdown
                        || saved.answer != self.current.answer
                        || saved.minimum_words != self.current.minimum_words
                        || (self.group_id != self.current.group_id
                            && saved.group_id != self.current.group_id)
                        || (self.tags != self.current.tags && saved.tags != self.current.tags)
                    {
                        self.save_status =
                            "本地记录已更新；当前编辑内容仍保留，修改并保存会写入当前内容".into();
                    }
                    self.current.reviews = saved.reviews.clone();
                    if self.tags == self.current.tags {
                        self.tags.clone_from(&saved.tags);
                        self.current.tags.clone_from(&saved.tags);
                    }
                    if self.group_id == self.current.group_id {
                        self.group_id.clone_from(&saved.group_id);
                        self.current.group_id.clone_from(&saved.group_id);
                    }
                } else if self.entries.iter().any(|entry| entry.id == self.current.id) {
                    self.save_status =
                        "本地列表已更新；当前内容仍保留在编辑框，修改后可重新保存".into();
                }
                self.entries = entries;
                self.groups = groups;
                if matches!(&self.group_filter, GroupFilter::Group(id) if !self.groups.iter().any(|group| &group.id == id))
                {
                    self.group_filter = GroupFilter::All;
                    self.tag_filter = None;
                }
                self.load_error = None;
                cx.notify();
                Ok(())
            }
            Err(error) => {
                self.load_error = Some(format!("刷新写作列表失败：{error:#}"));
                cx.notify();
                Err(error)
            }
        }
    }

    fn upsert(&mut self, saved: Entry) {
        let saved = ordered_history(saved);
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == saved.id) {
            *entry = saved;
        } else {
            self.entries.push(saved);
        }
        self.entries.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    }

    pub(crate) fn select_entry_by_id(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let entry = self
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .cloned()
            .or_else(|| writing::get(&self.lib, id).ok().flatten());
        let Some(entry) = entry else {
            return false;
        };
        if !self.in_group(&entry) {
            self.group_filter = GroupFilter::All;
        }
        self.load_entry(entry, window, cx);
        cx.notify();
        true
    }

    fn load_entry(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        let entry = ordered_history(entry);
        self.autosave.take();
        self.prompt_markdown = entry.prompt_markdown;
        self.prompt_preview = entry.prompt_markdown;
        self.tags.clone_from(&entry.tags);
        self.group_id.clone_from(&entry.group_id);
        self.tag_error = None;
        self.tag_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.title.update(cx, |input, cx| {
            input.set_value(entry.title.clone(), window, cx)
        });
        self.prompt.update(cx, |input, cx| {
            input.set_value(entry.prompt.clone(), window, cx)
        });
        self.answer.update(cx, |input, cx| {
            input.set_value(entry.answer.clone(), window, cx)
        });
        self.minimum_words.update(cx, |input, cx| {
            input.set_value(
                entry
                    .minimum_words
                    .map_or_else(String::new, |count| count.to_string()),
                window,
                cx,
            )
        });
        self.review_view.select_latest(&entry.reviews);
        self.show_feedback = false;
        self.delete_confirm = None;
        self.save_status = if self.entries.iter().any(|saved| saved.id == entry.id) {
            format!("已保存 · {}", display_time(&entry.updated_at))
        } else {
            "输入后自动保存".into()
        };
        self.save_failed = false;
        self.current = entry;
        cx.notify();
    }

    fn select(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.flush(cx).is_err() {
            return;
        }
        match writing::get(&self.lib, id) {
            Ok(Some(entry)) => self.load_entry(entry, window, cx),
            Ok(None) => {
                self.load_error = Some("这篇写作已不存在，请刷新列表".into());
                cx.notify();
            }
            Err(error) => {
                self.load_error = Some(format!("读取写作失败：{error:#}"));
                cx.notify();
            }
        }
    }

    fn new_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.flush(cx).is_ok() {
            self.load_entry(self.draft_in_group(), window, cx);
            self.prompt.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    fn delete_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .correction
            .as_ref()
            .is_some_and(|task| task.entry_id == self.current.id)
        {
            return;
        }
        if self.delete_confirm.as_deref() != Some(self.current.id.as_str()) {
            self.delete_confirm = Some(self.current.id.clone());
            cx.notify();
            return;
        }
        match writing::delete(&self.lib, &self.current.id) {
            Ok(()) => {
                self.autosave.take();
                self.entries.retain(|entry| entry.id != self.current.id);
                let next = self
                    .filtered_entries()
                    .next()
                    .cloned()
                    .unwrap_or_else(|| self.draft_in_group());
                self.load_entry(next, window, cx);
            }
            Err(error) => {
                self.load_error = Some(format!("删除失败，写作内容仍保留：{error:#}"));
                cx.notify();
            }
        }
    }

    fn begin_correction(&mut self, mode: ReviewMode, cx: &mut Context<Self>) {
        if self.correction.is_some() || self.flush(cx).is_err() {
            return;
        }
        if let Err(error) = self.check_correction(cx) {
            self.correction_status = Some((error.to_string(), true));
            cx.notify();
            return;
        }
        let entry_id = self.current.id.clone();
        let title = display_title(&self.edited(cx));
        let cancel = process::cancel_token();
        let lib = self.lib.clone();
        // A queued worker must use the content captured by this click, even after autosave.
        let snapshot = self.edited(cx);
        let task_cancel = cancel.clone();
        let worker = cx.background_executor().spawn(async move {
            writing::review_snapshot_with_mode(&lib, &snapshot, mode, &task_cancel, |_| {})
        });
        self.correction = Some(CorrectionTask {
            entry_id: entry_id.clone(),
            title,
            cancel,
        });
        self.correction_status = None;
        self.correction_task = Some(cx.spawn(async move |this, cx| {
            let result = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.finish_correction(&entry_id, result, cx);
            });
        }));
        cx.notify();
    }

    fn check_correction(&self, cx: &App) -> Result<()> {
        let entry = self.edited(cx);
        if entry.prompt.trim().is_empty() || entry.answer.trim().is_empty() {
            bail!("请先填写写作题目和作答，再提交 AI 批改");
        }
        Ok(())
    }

    fn finish_correction(&mut self, id: &str, result: Result<Review>, cx: &mut Context<Self>) {
        let cancelled = self
            .correction
            .as_ref()
            .is_some_and(|task| task.cancel.load(Ordering::SeqCst));
        let title = self
            .correction
            .as_ref()
            .map(|task| task.title.clone())
            .unwrap_or_default();
        self.correction = None;
        match result {
            Ok(review) => {
                if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) {
                    entry.reviews.retain(|saved| saved.id != review.id);
                    entry.reviews.insert(0, review.clone());
                    entry.updated_at = review.created_at.clone();
                }
                if self.current.id == id {
                    self.current.reviews.retain(|saved| saved.id != review.id);
                    self.current.reviews.insert(0, review.clone());
                    self.current.updated_at = review.created_at.clone();
                    self.review_view.select_id(review.id);
                }
                self.entries.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
                self.correction_status = Some((format!("“{title}”批改完成，原稿已保留"), false));
            }
            Err(_) if cancelled => {
                self.correction_status = Some((format!("“{title}”的 AI 批改已取消"), false));
            }
            Err(error) => {
                self.correction_status = Some((format!("“{title}”批改失败：{error:#}"), true));
            }
        }
        cx.notify();
    }

    fn cancel_correction(&mut self, cx: &mut Context<Self>) {
        if let Some(task) = &self.correction {
            task.cancel.store(true, Ordering::SeqCst);
        }
        cx.notify();
    }

    fn show_feedback(&mut self, show: bool, cx: &mut Context<Self>) {
        self.show_feedback = show;
        self.review_view.show_submission = false;
        self.review_view.show_notes = false;
        self.page_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn pick_answer_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entry_id = self.current.id.clone();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("导入作答草稿（.txt 或 .md）".into()),
        });
        cx.spawn_in(window, async move |this, window| {
            let path = match picker.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let Some(path) = path else { return };
            let text = window
                .background_executor()
                .spawn(async move { writing::read_draft_file(&path) })
                .await;
            let _ = this.update_in(window, |this, window, cx| {
                if this.current.id != entry_id {
                    return;
                }
                match text.and_then(|incoming| {
                    let current = this.answer.read(cx).value().to_string();
                    writing::append_draft_text(&current, &incoming)
                }) {
                    Ok(combined) => {
                        this.answer
                            .update(cx, |input, cx| input.replace_all(combined, window, cx));
                        this.changed(cx);
                    }
                    Err(error) => {
                        let owner = this.owner.clone();
                        let message = format!("导入作答草稿失败：{error:#}");
                        let _ = owner.update(cx, |app, cx| {
                            app.report_status(FeedbackKind::Error, message);
                            cx.notify();
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clipboard_html(&self) -> Option<String> {
        #[cfg(all(feature = "probes", target_os = "macos"))]
        if let Some(board) = &self.test_pasteboard {
            return super::writing_clipboard::html_from_board(board);
        }
        super::writing_clipboard::read_html()
    }

    fn paste_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(markdown) = self
            .clipboard_html()
            .and_then(|html| writing_format::from_html(&html))
        else {
            // The Input handles the normal paste action when there is no usable HTML.
            cx.propagate();
            return;
        };
        let already_markdown = self.prompt_markdown;
        self.prompt.update(cx, |input, cx| {
            let len = input.value().encode_utf16().count();
            let selection = input
                .selected_text_range(false, window, cx)
                .map_or(len..len, |selection| selection.range);
            if selection == (0..len) {
                input.replace(markdown, window, cx);
            } else if already_markdown {
                input.replace(format!("\n\n{markdown}\n\n"), window, cx);
            } else {
                // Keep the untouched parts literal when converting a plain-text draft.
                let before = input
                    .text_for_range(0..selection.start, &mut None, window, cx)
                    .unwrap_or_default();
                let after = input
                    .text_for_range(selection.end..len, &mut None, window, cx)
                    .unwrap_or_default();
                let body = [
                    writing_format::escape_plain(&before),
                    markdown,
                    writing_format::escape_plain(&after),
                ]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
                input.replace_text_in_range(Some(0..len), &body, window, cx);
            }
        });
        self.prompt_markdown = true;
        self.prompt_preview = true;
        cx.stop_propagation();
        cx.notify();
    }

    fn tag_editor(&self, cx: &Context<Self>) -> Div {
        let mut tags = div().flex().flex_wrap().items_center().gap_2();
        for tag in &self.tags {
            let name = tag.clone();
            tags = tags.child(
                Button::new(SharedString::from(format!("writing-remove-tag-{tag}")))
                    .small()
                    .outline()
                    .label(format!("{tag} ×"))
                    .tooltip(format!("移除标签「{tag}」"))
                    .on_click(cx.listener(move |this, _, _, cx| this.remove_tag(&name, cx))),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("题目标签"),
            )
            .when(!self.tags.is_empty(), |field| field.child(tags))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(240.))
                            .max_w_full()
                            .child(Input::new(&self.tag_input)),
                    )
                    .child(
                        Button::new("writing-add-tag")
                            .label("添加标签")
                            .outline()
                            .disabled(self.tag_input.read(cx).value().trim().is_empty())
                            .on_click(cx.listener(|this, _, window, cx| this.add_tag(window, cx))),
                    ),
            )
            .when_some(self.tag_error.clone(), |field, message| {
                field.child(div().text_sm().text_color(cx.theme().danger).child(message))
            })
    }

    fn writing_list_heading(&self, cx: &Context<Self>) -> Div {
        let tags = self
            .entries
            .iter()
            .filter(|entry| self.in_group(entry))
            .flat_map(|entry| &entry.tags)
            .map(|tag| (tag.to_ascii_lowercase(), tag.clone()))
            .collect::<BTreeMap<_, _>>();
        let selected_group_id = match &self.group_filter {
            GroupFilter::Group(id) if self.groups.iter().any(|group| group.id == *id) => {
                Some(id.clone())
            }
            _ => None,
        };
        let heading = div()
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
                            .child("我的写作"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .when_some(selected_group_id, |row, id| {
                                row.child(
                                    Button::new("writing-rename-group")
                                        .small()
                                        .ghost()
                                        .label("改名")
                                        .tooltip("重命名当前写作分组")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_rename_group_form(id.clone(), window, cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("writing-new-group")
                                    .small()
                                    .outline()
                                    .label("＋ 新建组")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_group_form(window, cx)
                                    })),
                            ),
                    ),
            )
            .child(self.group_picker(false, cx));
        if tags.is_empty() && self.tag_filter.is_none() {
            return heading;
        }
        let filter = self.tag_filter.clone();
        let view = cx.entity().downgrade();
        let label = filter
            .as_ref()
            .map_or_else(|| "按标签筛选".into(), |tag| format!("标签：{tag}"));
        heading.child(
            Button::new("writing-tag-filter")
                .small()
                .outline()
                .w_full()
                .min_w_0()
                .child(div().flex_1().min_w_0().truncate().child(label))
                .dropdown_menu(move |mut menu, _, _| {
                    for option in std::iter::once(None).chain(tags.values().cloned().map(Some)) {
                        let name = option.as_deref().unwrap_or("全部标签");
                        let checked = match (&filter, &option) {
                            (Some(active), Some(tag)) => active.eq_ignore_ascii_case(tag),
                            (None, None) => true,
                            _ => false,
                        };
                        let view = view.clone();
                        menu = menu.item(
                            PopupMenuItem::new(name.to_owned())
                                .checked(checked)
                                .on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        this.set_tag_filter(option.clone(), cx)
                                    });
                                }),
                        );
                    }
                    menu.max_h(px(300.)).scrollable(true)
                }),
        )
    }

    fn group_picker(&self, moving: bool, cx: &Context<Self>) -> impl IntoElement {
        let current = if moving {
            self.group_id
                .clone()
                .map_or(GroupFilter::Ungrouped, GroupFilter::Group)
        } else {
            self.group_filter.clone()
        };
        let group_name = match &current {
            GroupFilter::All => "全部写作",
            GroupFilter::Ungrouped => "未分组",
            GroupFilter::Group(id) => self
                .groups
                .iter()
                .find(|group| &group.id == id)
                .map_or("未分组", |group| group.name.as_str()),
        };
        let owner = cx.entity().downgrade();
        let groups = self.groups.clone();
        Button::new(if moving {
            "writing-move-group"
        } else {
            "writing-select-group"
        })
        .small()
        .outline()
        .when_else(
            moving,
            |button| {
                button.max_w_full().min_w_0().child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(format!("移动分组 · {group_name}")),
                )
            },
            |button| {
                button.w_full().min_w_0().child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(group_name.to_owned()),
                )
            },
        )
        .dropdown_menu(move |mut menu, _, _| {
            let options = (!moving)
                .then_some((GroupFilter::All, "全部写作"))
                .into_iter()
                .chain([(GroupFilter::Ungrouped, "未分组")])
                .chain(
                    groups
                        .iter()
                        .map(|group| (GroupFilter::Group(group.id.clone()), group.name.as_str())),
                );
            for (filter, name) in options {
                let owner = owner.clone();
                menu = menu.item(
                    PopupMenuItem::new(name.to_owned())
                        .checked(current == filter)
                        .on_click(move |_, window, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                if moving {
                                    let id = match &filter {
                                        GroupFilter::Group(id) => Some(id.clone()),
                                        _ => None,
                                    };
                                    this.move_to_group(id, cx);
                                } else {
                                    this.switch_group(filter.clone(), window, cx);
                                }
                            });
                        }),
                );
            }
            menu.max_h(px(300.)).scrollable(true)
        })
    }

    fn writing_browser(&self, stacked: bool, cx: &Context<Self>) -> Div {
        let mut entries = div()
            .id("writing-saved-list")
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(if stacked { 150. } else { 390. }))
            .overflow_y_scroll();
        let mut count = 0;
        for entry in self.filtered_entries() {
            count += 1;
            let id = entry.id.clone();
            let title = display_title(entry);
            let tags = entry
                .tags
                .iter()
                .map(|tag| format!("#{tag}"))
                .collect::<Vec<_>>()
                .join("  ");
            let status = if entry.reviews.is_empty() {
                "草稿".to_owned()
            } else {
                format!("{} 次批改", entry.reviews.len())
            };
            entries = entries.child(
                Button::new(SharedString::from(format!("writing-entry-{id}")))
                    .ghost()
                    .w_full()
                    .min_w_0()
                    .h(px(if tags.is_empty() { 36. } else { 52. }))
                    .selected(entry.id == self.current.id)
                    .tooltip(title.clone())
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(div().truncate().child(title))
                                    .when(!tags.is_empty(), |text| {
                                        text.child(
                                            div()
                                                .truncate()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(tags),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(status),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.select(&id, window, cx))),
            );
        }
        if count == 0 {
            entries = entries.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(if self.tag_filter.is_some() {
                        "这个标签下暂无写作"
                    } else {
                        "当前分组暂无写作"
                    }),
            );
        }
        card(cx)
            .p_3()
            .when(!stacked, |browser| browser.w(px(252.)).flex_shrink_0())
            .child(self.writing_list_heading(cx))
            .when(
                self.creating_group || self.renaming_group.is_some(),
                |panel| {
                    let renaming = self.renaming_group.is_some();
                    panel.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(220.))
                                    .max_w_full()
                                    .child(Input::new(&self.group_input)),
                            )
                            .child(
                                Button::new("writing-create-group")
                                    .small()
                                    .primary()
                                    .label(if renaming {
                                        "保存名称"
                                    } else {
                                        "创建分组"
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if renaming {
                                            this.rename_group(cx);
                                        } else {
                                            this.create_group(window, cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("writing-cancel-group")
                                    .small()
                                    .outline()
                                    .label("取消")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.creating_group = false;
                                        this.renaming_group = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                },
            )
            .when_some(self.load_error.clone(), |browser, error| {
                browser.child(
                    div()
                        .text_sm()
                        .whitespace_normal()
                        .text_color(cx.theme().danger)
                        .child(error),
                )
            })
            .child(
                div()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .pt_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("文章 · {count} 篇")),
                    )
                    .child(entries)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                Button::new("writing-new")
                                    .small()
                                    .label("＋ 新建写作")
                                    .primary()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.new_draft(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("writing-reload")
                                    .small()
                                    .label("刷新列表")
                                    .outline()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let _ = this.reload(cx);
                                    })),
                            ),
                    ),
            )
    }

    fn writing_workspace(&self, browser: Div, detail: Div, stacked: bool) -> Div {
        let layout = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_start()
            .gap_4()
            .when(stacked, |layout| layout.flex_col())
            .child(browser)
            .child(detail.when(!stacked, |detail| detail.flex_1()));
        #[cfg(all(feature = "probes", target_os = "macos"))]
        let layout = if self.test_pasteboard.is_some() {
            let bounds = self.test_workspace_bounds.clone();
            layout
                .on_children_prepainted(move |children, _, _| bounds.set(children.try_into().ok()))
        } else {
            layout
        };
        layout
    }

    fn prompt_field(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let caption = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .min_h(EDITOR_HEADER_HEIGHT)
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("写作题目"),
            )
            .when(self.prompt_markdown, |caption| {
                caption.child(
                    Button::new("writing-prompt-mode")
                        .small()
                        .outline()
                        .label(if self.prompt_preview {
                            "编辑题目"
                        } else {
                            "预览格式"
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.prompt_preview = !this.prompt_preview;
                            if !this.prompt_preview {
                                this.prompt.update(cx, |input, cx| input.focus(window, cx));
                            }
                            cx.notify();
                        })),
                )
            });
        let body = if self.prompt_preview {
            div()
                .id("writing-prompt-preview")
                .h(EDITOR_HEIGHT)
                .overflow_y_scroll()
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().background)
                .child(
                    TextView::markdown(
                        "writing-prompt-markdown",
                        self.prompt.read(cx).value().to_string(),
                    )
                    .style(
                        TextViewStyle {
                            heading_base_font_size: BODY_FONT_SIZE,
                            ..Default::default()
                        }
                        .heading_font_size(|level, base| {
                            base + px(match level {
                                1 => 8.,
                                2 => 4.,
                                _ => 0.,
                            })
                        }),
                    )
                    .text_size(BODY_FONT_SIZE)
                    .line_height(relative(BODY_LINE_SPACING))
                    .selectable(true),
                )
                .into_any_element()
        } else {
            div()
                .capture_action(cx.listener(|this, _: &Paste, window, cx| {
                    this.paste_prompt(window, cx);
                }))
                .child(body_input(&self.prompt))
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(caption)
            .child(body)
            .when(!self.prompt_preview, |field| {
                field.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("支持从网页带格式粘贴，保留段落、列表及常用强调样式。"),
                )
            })
    }

    fn review_action(&mut self, action: ReviewAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.review_view.apply_local(&action) {
            cx.notify();
            return;
        }
        match action {
            ReviewAction::FollowUp(id) => self.follow_up_review(&id, window, cx),
            ReviewAction::ApplyRevision(text) => {
                self.answer
                    .update(cx, |input, cx| input.replace_all(text, window, cx));
                self.show_feedback = false;
                self.changed(cx);
                let owner = self.owner.clone();
                window.defer(cx, move |_, cx| {
                    let _ = owner.update(cx, |app, cx| {
                        app.report_status(
                            FeedbackKind::Info,
                            "已采纳建议稿到作答草稿，原提交快照仍保留在批改历史".into(),
                        );
                        cx.notify();
                    });
                });
            }
            ReviewAction::SaveSkill(prefill) => {
                let owner = self.owner.clone();
                window.defer(cx, move |window, cx| {
                    let _ = owner.update(cx, |app, cx| {
                        app.handle(
                            Action::Skill(crate::domains::skills::Command::NewPrefilled(prefill)),
                            window,
                            cx,
                        );
                    });
                });
            }
            ReviewAction::Select(_)
            | ReviewAction::ToggleSubmission
            | ReviewAction::ToggleNotes => {}
        }
        cx.notify();
    }

    fn follow_up_review(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.current.reviews.iter().find(|review| review.id == id) else {
            return;
        };
        let context = review.follow_up_context();
        let owner = self.owner.clone();
        window.defer(cx, move |window, cx| {
            let _ = owner.update(cx, |app, cx| quote_review(app, context, window, cx));
        });
    }

    fn correction_history(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let source_label = format!("写作练习 · {}", display_title(&self.current));
        correction_history(
            self.review_view
                .history(&self.current.reviews, source_label),
            Self::review_action,
            window,
            cx,
        )
    }
}

impl Drop for WritingView {
    fn drop(&mut self) {
        if let Some(task) = &self.correction {
            task.cancel.store(true, Ordering::SeqCst);
        }
    }
}

impl Render for WritingView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty = self.is_dirty(cx);
        let saved = self.entries.iter().any(|entry| entry.id == self.current.id);
        let answer = self.answer.read(cx).value();
        let character_count = answer.chars().count();
        let word_count = writing::answer_word_count(answer.as_ref());
        let minimum_words = self.minimum_words_value(cx);
        let prompt_count = self.prompt.read(cx).value().chars().count();
        let title_count = self.title.read(cx).value().chars().count();
        let running_here = self
            .correction
            .as_ref()
            .is_some_and(|task| task.entry_id == self.current.id);
        let navigation_width = self.owner.upgrade().map_or(px(0.), |owner| {
            px(224. * owner.read(cx).navigation_progress())
        });
        let assistant_width = self.owner.upgrade().map_or(px(0.), |owner| {
            let owner = owner.read(cx);
            px(if owner.assistant_embedded {
                owner.assistant_width
            } else {
                0.
            })
        });
        let stacked =
            window.viewport_size().width - navigation_width - assistant_width - px(64.) < px(800.);
        let browser = self.writing_browser(stacked, cx);
        let mut content = div().w_full().min_w_0().flex().flex_col().gap_4();
        if let Some(task) = &self.correction {
            let cancelling = task.cancel.load(Ordering::SeqCst);
            content = content.child(card(cx).bg(cx.theme().accent)
                .child(div().flex().flex_wrap().items_center().justify_between().gap_3()
                    .child(div().flex_1().min_w(px(160.)).flex().flex_col().gap_1()
                        .child(format!("{}“{}”", if cancelling { "正在取消批改：" } else { "正在批改：" }, task.title))
                        .child(div().text_sm().text_color(cx.theme().muted_foreground)
                            .child("可继续编辑或切换学习模块，反馈将保存到原篇；批改以提交时内容为准。")))
                    .child(Button::new("writing-cancel-review").label(if cancelling { "正在取消…" } else { "取消批改" }).outline().disabled(cancelling)
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_correction(cx))))));
        } else if let Some((message, failed)) = &self.correction_status {
            let message = message.clone();
            let failed = *failed;
            let copy_message = message.clone();
            content = content.child(
                card(cx)
                    .text_color(if failed {
                        cx.theme().danger
                    } else {
                        cx.theme().primary
                    })
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap_3()
                            .child(div().flex_1().min_w_0().child(message))
                            .when(failed, |row| {
                                row.child(
                                    Button::new("writing-copy-correction-error")
                                        .small()
                                        .outline()
                                        .label("复制错误")
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy_message.clone(),
                                            ));
                                        })),
                                )
                            }),
                    ),
            );
        }
        if !self.current.reviews.is_empty() {
            content = content.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("writing-show-draft")
                            .label("原稿")
                            .outline()
                            .selected(!self.show_feedback)
                            .on_click(cx.listener(|this, _, _, cx| this.show_feedback(false, cx))),
                    )
                    .child(
                        Button::new("writing-show-feedback")
                            .label("批改结果")
                            .outline()
                            .selected(self.show_feedback)
                            .on_click(cx.listener(|this, _, _, cx| this.show_feedback(true, cx))),
                    ),
            );
            if self.show_feedback {
                return self.writing_workspace(
                    browser,
                    content.child(self.correction_history(window, cx)),
                    stacked,
                );
            }
        }
        // Flex wrapping uses the editor's available width, including when a sidebar is open.
        let editors = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_start()
            .gap_4()
            .child(
                editor_column().child(self.prompt_field(window, cx)).child(
                    div()
                        .text_xs()
                        .text_color(if prompt_count > writing::MAX_PROMPT_CHARS {
                            cx.theme().danger
                        } else {
                            cx.theme().muted_foreground
                        })
                        .child(format!(
                            "题目 {prompt_count} / {} 字符",
                            writing::MAX_PROMPT_CHARS
                        )),
                ),
            )
            .child(
                editor_column()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .min_h(EDITOR_HEADER_HEIGHT)
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("我的作答")
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(word_status_badge(
                                        "writing-answer-word-count",
                                        word_count,
                                        minimum_words,
                                        cx,
                                    ))
                                    .child(
                                        Button::new("writing-import-answer-draft")
                                            .small()
                                            .outline()
                                            .label("导入文本")
                                            .tooltip(
                                                "支持 UTF-8 的 .txt 和 .md，有内容时追加到末尾",
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.pick_answer_draft(window, cx)
                                            })),
                                    ),
                            ),
                    )
                    .child(body_input(&self.answer))
                    .child(char_count_text(
                        "作答",
                        character_count,
                        writing::MAX_ANSWER_CHARS,
                        cx,
                    )),
            );
        #[cfg(all(feature = "probes", target_os = "macos"))]
        let editors = if self.test_pasteboard.is_some() {
            let bounds = self.test_column_bounds.clone();
            editors
                .on_children_prepainted(move |children, _, _| bounds.set(children.try_into().ok()))
        } else {
            editors
        };
        let mut editor = card(cx)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if saved { "编辑写作" } else { "新草稿" }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .when(saved, |controls| {
                                controls.child(self.group_picker(true, cx))
                            })
                            .child(
                                Button::new("writing-delete")
                                    .label("删除这篇")
                                    .ghost()
                                    .disabled(!saved || running_here)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.delete_current(window, cx)
                                    })),
                            ),
                    ),
            )
            .child(field("标题（可选）", Input::new(&self.title)))
            .child(
                div()
                    .text_xs()
                    .text_color(if title_count > writing::MAX_TITLE_CHARS {
                        cx.theme().danger
                    } else {
                        cx.theme().muted_foreground
                    })
                    .child(format!(
                        "标题 {title_count} / {} 字符",
                        writing::MAX_TITLE_CHARS
                    )),
            )
            .child(self.tag_editor(cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("最低词数"),
                    )
                    .child(div().w(px(120.)).child(Input::new(&self.minimum_words)))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("留空表示不设目标；低于目标时，AI 批改会说明差额并教你如何扩充"),
                    ),
            )
            .child(editors)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_3()
                    .child(
                        Button::new("writing-save")
                            .label("保存写作")
                            .outline()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = this.flush(cx);
                            })),
                    )
                    .child(
                        Button::new("writing-review")
                            .label("综合批改")
                            .primary()
                            .disabled(self.correction.is_some())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.begin_correction(ReviewMode::Overview, cx)
                            })),
                    )
                    .child(
                        Button::new("writing-review-edits")
                            .label("逐处修改")
                            .outline()
                            .disabled(self.correction.is_some())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.begin_correction(ReviewMode::LineEdits, cx)
                            })),
                    )
                    .when(!self.current.reviews.is_empty(), |bar| {
                        bar.child(
                            Button::new("writing-open-feedback")
                                .label("查看批改结果")
                                .outline()
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.show_feedback(true, cx)),
                                ),
                        )
                    })
                    .child(save_status_row(
                        self.save_status.clone(),
                        self.save_failed,
                        dirty,
                        "writing-copy-save-error",
                        self.save_failed.then(|| self.save_status.clone()),
                        cx,
                    )),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("点击 AI 批改会把本次题目和作答发送至「设置」中配置的大模型服务；批改结果可用“追问 AI”继续提问。"),
            );
        if self.delete_confirm.as_deref() == Some(self.current.id.as_str()) {
            editor = editor.child(
                div()
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().danger)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(format!(
                        "确认永久删除“{}”及其 {} 条批改记录？当前未保存的编辑也会丢弃。",
                        display_title(&self.edited(cx)),
                        self.current.reviews.len()
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                Button::new("writing-confirm-delete")
                                    .label("确认删除这篇及批改历史")
                                    .danger()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.delete_current(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("writing-keep-entry")
                                    .label("保留写作")
                                    .outline()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.delete_confirm = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        }
        self.writing_workspace(browser, content.child(editor), stacked)
    }
}

pub(super) enum ReviewAction {
    Select(String),
    FollowUp(String),
    ToggleSubmission,
    ToggleNotes,
    ApplyRevision(String),
    SaveSkill(SkillPrefill),
}

mod draft_ui;
mod review_ui;
use draft_ui::*;
pub(super) use draft_ui::{
    DRAFT_AUTOSAVE_DELAY, SkillPrefill, char_count_text, save_status_row,
    skill_prefill_from_selection, word_status_badge,
};
use review_ui::*;
pub(super) use review_ui::{ReviewViewState, correction_history, quote_review};
