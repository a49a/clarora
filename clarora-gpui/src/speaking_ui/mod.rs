//! Question library for the speaking workspace.
use super::*;
use clarora_gpui::{
    speaking::{self, AudioEdit, Group, LibraryAudioImport, Question},
    writing::{Review, ReviewMode, ReviewSubject},
};
use writing_ui::{ReviewAction, ReviewViewState};

const SPEAKING_RATES: [f64; 8] = [0.6, 0.7, 0.8, 0.9, 1., 1.25, 1.5, 2.];

pub(super) fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek(), bi.peek()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(&ac), Some(&bc)) if ac.is_ascii_digit() && bc.is_ascii_digit() => {
                let mut a_digits = String::new();
                while let Some(&c) = ai.peek() {
                    if c.is_ascii_digit() {
                        a_digits.push(c);
                        ai.next();
                    } else {
                        break;
                    }
                }
                let mut b_digits = String::new();
                while let Some(&c) = bi.peek() {
                    if c.is_ascii_digit() {
                        b_digits.push(c);
                        bi.next();
                    } else {
                        break;
                    }
                }
                let a_trim = a_digits.trim_start_matches('0');
                let b_trim = b_digits.trim_start_matches('0');
                let ord = a_trim
                    .len()
                    .cmp(&b_trim.len())
                    .then_with(|| a_trim.cmp(b_trim))
                    .then_with(|| a_digits.len().cmp(&b_digits.len()));
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
            (Some(&ac), Some(&bc)) => {
                let ord = ac
                    .to_lowercase()
                    .cmp(bc.to_lowercase())
                    .then_with(|| ac.cmp(&bc));
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
                ai.next();
                bi.next();
            }
        }
    }
}

pub(super) enum PromptText {
    Transcript(String),
    ImageText(String),
    Translation { source: String, text: String },
}

#[cfg(feature = "probes")]
type SpeakingLayoutBounds = std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>;

#[derive(Default)]
struct PromptWaveform {
    path: Option<PathBuf>,
    worker: Option<(Cancel, mpsc::Receiver<Result<Waveform>>)>,
    result: Option<Result<Waveform>>,
    bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    start_at: f64,
}

impl Drop for PromptWaveform {
    fn drop(&mut self) {
        if let Some((cancel, _)) = &self.worker {
            cancel.store(true, Ordering::SeqCst);
        }
    }
}

#[derive(Default)]
pub(super) struct SpeakingLibrary {
    groups: Vec<Group>,
    questions: Vec<Question>,
    current: Option<Question>,
    audio_edit: AudioEdit,
    rate: Option<f64>,
    waveform: PromptWaveform,
    draft_audio_bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    translation: Option<(String, String)>,
    creating_group: bool,
    renaming_group: bool,
    editing_group_tags: bool,
    editing_title: bool,
    linking_library_audio: bool,
    library_group_filter: Option<String>,
    library_selected_ids: std::collections::BTreeSet<String>,
    library_audio_exists: std::collections::HashMap<String, bool>,
    library_skip_subtitles: bool,
    tag_filter: Option<String>,
    saving: bool,
    draft_autosave: Option<Task<()>>,
    draft_save_error: Option<String>,
    show_reviews: bool,
    review_view: ReviewViewState,
    review_scroll: ScrollHandle,
    #[cfg(feature = "probes")]
    layout_probe: Option<SpeakingLayoutBounds>,
}

impl AppView {
    pub(super) fn speaking_current_label(&self) -> Option<String> {
        self.speaking.current.as_ref().map(Question::label)
    }

    pub(super) fn reload_speaking_questions(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let groups = speaking::list_groups(&self.lib)?;
        let questions = speaking::list(&self.lib)?;
        if self.speaking.rate.is_none() {
            self.speaking.rate = Some(
                self.lib
                    .setting("speaking_prompt_rate")
                    .ok()
                    .and_then(|value| value.parse().ok())
                    .filter(|rate| SPEAKING_RATES.contains(rate))
                    .unwrap_or(1.),
            );
        }
        let initial = self.speaking.current.is_none()
            && self.value(crate::InputKey::Reference, cx).is_empty();
        self.speaking.groups = groups;
        self.speaking.questions = questions;
        if initial && let Some(group) = self.speaking.groups.first() {
            let id = group.id.clone();
            self.open_speaking_group(&id, window, cx);
        }
        Ok(())
    }

    fn speaking_locked(&self) -> bool {
        self.speaking.saving || self.recording.is_some() || self.tasks.foreground.is_running()
    }

    fn speaking_dirty(&self, cx: &App) -> bool {
        self.speaking_draft_dirty(cx) || self.speaking_question_dirty(cx)
    }

    fn speaking_question_dirty(&self, cx: &App) -> bool {
        self.speaking.current.as_ref().is_some_and(|question| {
            self.value(crate::InputKey::SpeakingTitle, cx).trim() != question.title
                || self.value(crate::InputKey::Reference, cx) != question.text
                || self.speaking_translation(cx) != question.translation.as_deref()
                || !matches!(self.speaking.audio_edit, AudioEdit::Keep)
        })
    }

    fn speaking_draft_dirty(&self, cx: &App) -> bool {
        self.speaking.current.as_ref().is_some_and(|question| {
            self.inputs
                .textarea(crate::InputKey::SpeakingAnswerDraft)
                .read(cx)
                .value()
                .as_ref()
                != question.answer_draft
                || self.speaking_target_words(cx) != question.target_words
        })
    }

    fn speaking_target_words(&self, cx: &App) -> Option<usize> {
        self.inputs[crate::InputKey::SpeakingTargetWords]
            .read(cx)
            .value()
            .as_ref()
            .trim()
            .parse()
            .ok()
    }

    pub(super) fn schedule_speaking_draft_save(&mut self, cx: &mut Context<Self>) {
        self.speaking.draft_autosave.take();
        self.speaking.draft_save_error = None;
        if self.speaking_draft_dirty(cx) {
            self.speaking.draft_autosave = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(writing_ui::DRAFT_AUTOSAVE_DELAY)
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if !this.speaking.saving {
                        let _ = this.flush_speaking_draft(cx);
                    }
                });
            }));
        }
        cx.notify();
    }

    pub(super) fn flush_speaking_draft(&mut self, cx: &mut Context<Self>) -> Result<()> {
        self.speaking.draft_autosave.take();
        if !self.speaking_draft_dirty(cx) {
            return Ok(());
        }
        ensure!(!self.speaking.saving, "口语题目正在保存，请稍候");
        let answer = self.value(crate::InputKey::SpeakingAnswerDraft, cx);
        let target_words = self.speaking_target_words(cx);
        speaking::validate_target_words(target_words)?;
        let question = self.speaking.current.as_mut().unwrap();
        let result = speaking::save_answer_draft(&self.lib, question, &answer, target_words);
        match &result {
            Ok(()) => {
                question.answer_draft = answer.clone();
                question.target_words = target_words;
                if let Some(saved) = self
                    .speaking
                    .questions
                    .iter_mut()
                    .find(|saved| saved.id == question.id)
                {
                    saved.answer_draft = answer;
                    saved.target_words = target_words;
                } else {
                    self.speaking.questions.insert(0, question.clone());
                }
                self.speaking.draft_save_error = None;
            }
            Err(error) => self.speaking.draft_save_error = Some(error.to_string()),
        }
        cx.notify();
        result
    }

    fn may_switch_speaking_question(&mut self, cx: &mut Context<Self>) -> bool {
        if self.speaking_locked() {
            return false;
        }
        if let Err(error) = self.flush_speaking_draft(cx) {
            self.report_status(FeedbackKind::Error, format!("作答草稿尚未保存：{error:#}"));
            cx.notify();
            return false;
        }
        if self.speaking_dirty(cx) {
            self.report_status(
                FeedbackKind::Info,
                "请先保存当前题目，或点击「撤销编辑」".into(),
            );
            return false;
        }
        true
    }

    fn set_speaking_question(
        &mut self,
        question: Question,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.speaking.draft_autosave.take();
        self.speaking.draft_save_error = None;
        self.stop_speaking_prompt();
        self.speaking.waveform.start_at = 0.;
        self.speaking.show_reviews = false;
        self.speaking.review_view.reset();
        self.speaking
            .review_scroll
            .set_offset(point(px(0.), px(0.)));
        self.speaking.editing_title = false;
        self.speaking.renaming_group = false;
        self.speaking.linking_library_audio = false;
        self.speaking.library_selected_ids.clear();
        self.set(
            crate::InputKey::SpeakingTitle,
            question.title.clone(),
            window,
            cx,
        );
        self.set(
            crate::InputKey::Reference,
            question.text.clone(),
            window,
            cx,
        );
        self.set(
            crate::InputKey::SpeakingAnswerDraft,
            question.answer_draft.clone(),
            window,
            cx,
        );
        self.set(
            crate::InputKey::SpeakingTargetWords,
            question
                .target_words
                .map_or_else(String::new, |count| count.to_string()),
            window,
            cx,
        );
        self.speaking.translation = question
            .translation
            .clone()
            .map(|text| (question.text.clone(), text));
        self.speaking.current = Some(question);
        self.speaking.audio_edit = AudioEdit::Keep;
        self.recorded = None;
        self.output.clear();
        cx.notify();
    }

    pub(super) fn open_speaking_delete_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(self.page == "speaking", "请先进入口语练习");
        ensure!(!self.speaking_locked(), "请先等待当前任务完成");
        let question = self.speaking.current.clone().context("请先选择题目")?;
        let saved = self
            .speaking
            .questions
            .iter()
            .any(|item| item.id == question.id);
        let id = question.id.clone();
        let group_id = question.group_id.clone();
        let label = question.label();
        let view = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, window, cx| {
            let confirm = view.clone();
            let id = id.clone();
            let group_id = group_id.clone();
            dialog
                .title(if saved {
                    "删除这道题？"
                } else {
                    "放弃未保存的题目？"
                })
                .confirm()
                .w((window.viewport_size().width - px(32.)).min(px(520.)))
                .button_props(
                    DialogButtonProps::default()
                        .cancel_text("取消")
                        .ok_text(if saved { "确认删除" } else { "放弃题目" })
                        .ok_variant(ButtonVariant::Danger),
                )
                .child(div().text_sm().child(format!("题目：{label}")))
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(if saved {
                            "题目、作答草稿和批改历史会从本机删除；原始音频文件保留。此操作不能撤销。"
                        } else {
                            "这道题还没有保存到题库；放弃后不会保留当前编辑内容。"
                        }),
                )
                .on_ok(move |_, window, cx| {
                    confirm
                        .update(cx, |this, cx| {
                            let result = if saved {
                                clarora_gpui::speaking::delete(&this.lib, &id)
                            } else {
                                Ok(())
                            };
                            match result {
                                Ok(()) => {
                                    this.speaking.questions.retain(|item| item.id != id);
                                    let next = this
                                        .speaking
                                        .questions
                                        .iter()
                                        .find(|item| item.group_id == group_id)
                                        .cloned()
                                        .unwrap_or_else(|| Question::draft(group_id.clone()));
                                    this.set_speaking_question(next, window, cx);
                                    this.report_status(
                                        FeedbackKind::Info,
                                        if saved {
                                            "题目已删除；原始音频文件保留".to_string()
                                        } else {
                                            "已放弃未保存的题目".to_string()
                                        },
                                    );
                                    true
                                }
                                Err(error) => {
                                    this.report_status(
                                        FeedbackKind::Error,
                                        format!("删除题目失败：{error:#}"),
                                    );
                                    cx.notify();
                                    false
                                }
                            }
                        })
                        .unwrap_or(true)
                })
        });
        Ok(())
    }

    pub(super) fn select_speaking_group_by_id(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.speaking.groups.iter().any(|group| group.id == id) {
            return false;
        }
        self.open_speaking_group(id, window, cx);
        true
    }

    fn open_speaking_group(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self
            .speaking
            .questions
            .iter()
            .find(|question| question.group_id == id)
            .cloned();
        self.speaking.editing_group_tags = false;
        self.set(crate::InputKey::SpeakingGroupTag, "", window, cx);
        self.set_speaking_question(
            saved.unwrap_or_else(|| Question::draft(id.to_owned())),
            window,
            cx,
        );
    }

    fn begin_speaking_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let date = chrono::Local::now().format("%Y-%-m-%-d").to_string();
        let mut name = date.clone();
        for index in 2.. {
            if !self.speaking.groups.iter().any(|group| group.name == name) {
                break;
            }
            name = format!("{date} ({index})");
        }
        self.speaking.creating_group = true;
        self.speaking.renaming_group = false;
        self.set(crate::InputKey::SpeakingGroup, name, window, cx);
        self.inputs[crate::InputKey::SpeakingGroup].update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    pub(super) fn submit_speaking_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.speaking_locked() {
            return;
        }
        if self.speaking.renaming_group {
            self.rename_speaking_group(cx);
        } else if self.speaking.creating_group {
            self.create_speaking_group(window, cx);
        }
    }

    fn begin_rename_speaking_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(group) = self.speaking.current.as_ref().and_then(|question| {
            self.speaking
                .groups
                .iter()
                .find(|group| group.id == question.group_id)
                .cloned()
        }) else {
            return;
        };
        self.speaking.renaming_group = true;
        self.speaking.creating_group = false;
        self.set(crate::InputKey::SpeakingGroup, group.name, window, cx);
        self.inputs[crate::InputKey::SpeakingGroup].update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn rename_speaking_group(&mut self, cx: &mut Context<Self>) {
        let Some(group_id) = self
            .speaking
            .current
            .as_ref()
            .map(|question| question.group_id.clone())
        else {
            return;
        };
        match speaking::rename_group(
            &self.lib,
            &group_id,
            &self.value(crate::InputKey::SpeakingGroup, cx),
        ) {
            Ok(updated) => {
                if let Some(slot) = self
                    .speaking
                    .groups
                    .iter_mut()
                    .find(|group| group.id == updated.id)
                {
                    *slot = updated;
                }
                self.speaking.renaming_group = false;
                self.report_status(FeedbackKind::Info, "口语分组已改名".into());
            }
            Err(error) => self.report_status(
                FeedbackKind::Error,
                format!("重命名口语分组失败：{error:#}"),
            ),
        }
        cx.notify();
    }

    fn create_speaking_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_switch_speaking_question(cx) {
            cx.notify();
            return;
        }
        match speaking::create_group(&self.lib, &self.value(crate::InputKey::SpeakingGroup, cx)) {
            Ok(group) => {
                let id = group.id.clone();
                self.speaking.groups.insert(0, group);
                self.speaking.creating_group = false;
                self.speaking.tag_filter = None;
                self.open_speaking_group(&id, window, cx);
            }
            Err(error) => {
                self.report_status(FeedbackKind::Error, format!("新建口语分组失败：{error:#}"))
            }
        }
        cx.notify();
    }

    fn pick_speaking_prompt(&mut self, cx: &mut Context<Self>) {
        if self.speaking_locked() || self.speaking_prompt_audio().is_some() {
            return;
        }
        self.speaking.linking_library_audio = false;
        let Some(question) = &self.speaking.current else {
            return;
        };
        let question_id = question.id.clone();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picker.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| {
                    if this.page == "speaking"
                        && !this.speaking_locked()
                        && this.speaking_prompt_audio().is_none()
                        && this
                            .speaking
                            .current
                            .as_ref()
                            .is_some_and(|question| question.id == question_id)
                    {
                        this.stop_speaking_prompt();
                        this.speaking.audio_edit = AudioEdit::Import(path);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn begin_speaking_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.may_switch_speaking_question(cx)
            && let Some(group_id) = self
                .speaking
                .current
                .as_ref()
                .map(|question| question.group_id.clone())
        {
            self.set_speaking_question(Question::draft(group_id), window, cx);
            self.inputs
                .textarea(crate::InputKey::Reference)
                .update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn pick_speaking_image(&mut self, cx: &mut Context<Self>) {
        if self.speaking_locked() {
            return;
        }
        let Some(question) = &self.speaking.current else {
            return;
        };
        let id = question.id.clone();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picker.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| this.start_speaking_image(id, path, cx));
            }
        })
        .detach();
    }

    fn start_speaking_image(&mut self, id: String, path: PathBuf, cx: &mut Context<Self>) {
        if self.page != "speaking"
            || self.speaking_locked()
            || self
                .speaking
                .current
                .as_ref()
                .is_none_or(|question| question.id != id)
        {
            return;
        }
        self.begin_scoped(
            TaskScope::Material,
            "正在识别题目图片…",
            move |lib, cancel, _| {
                let text = ai::recognize_image_text(&lib, &path, &cancel)?;
                Ok(Outcome::SpeakingTextReady(id, PromptText::ImageText(text)))
            },
        );
        cx.notify();
    }

    fn save_speaking_question(&mut self, cx: &mut Context<Self>) {
        self.persist_speaking_question(None, cx);
    }

    fn persist_speaking_question(
        &mut self,
        review_mode: Option<ReviewMode>,
        cx: &mut Context<Self>,
    ) {
        if self.speaking.saving || self.tasks.foreground.is_running() {
            return;
        }
        let Some(mut question) = self.speaking.current.clone() else {
            return;
        };
        question.title = self.value(crate::InputKey::SpeakingTitle, cx);
        question.answer_draft = self.value(crate::InputKey::SpeakingAnswerDraft, cx);
        question.target_words = self.speaking_target_words(cx);
        question.text = self.value(crate::InputKey::Reference, cx);
        question.translation = self.speaking_translation(cx).map(str::to_owned);
        let lib = self.lib.clone();
        let audio = self.speaking.audio_edit.clone();
        self.speaking.draft_autosave.take();
        self.speaking.saving = true;
        let save = cx
            .background_executor()
            .spawn(async move { speaking::save(&lib, question, audio) });
        cx.spawn(async move |this, cx| {
            let result = save.await;
            let _ = this.update(cx, |this, cx| {
                this.speaking.saving = false;
                match result {
                    Ok(question) => {
                        this.speaking.draft_save_error = None;
                        let saved_path = question.audio.as_ref().map(|audio| audio.path.as_path());
                        if this.media.session.owner() == Some(&PlaybackOwner::Speaking)
                            && this.media.session.path.as_deref() != saved_path
                        {
                            this.stop_speaking_prompt();
                        }
                        if let Some(saved) = this
                            .speaking
                            .questions
                            .iter_mut()
                            .find(|saved| saved.id == question.id)
                        {
                            *saved = question.clone();
                        } else {
                            this.speaking.questions.insert(0, question.clone());
                        }
                        this.speaking.current = Some(question);
                        this.speaking.editing_title = false;
                        this.speaking.audio_edit = AudioEdit::Keep;
                        if let Some(mode) = review_mode {
                            this.request_speaking_review(mode);
                        } else {
                            this.report_status(FeedbackKind::Info, "口语题目已保存".into());
                        }
                    }
                    Err(error) => {
                        if this.speaking_draft_dirty(cx) {
                            this.speaking.draft_save_error = Some(error.to_string());
                        }
                        this.report_status(
                            FeedbackKind::Error,
                            format!("保存口语题目失败：{error:#}"),
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn start_speaking_review(&mut self, mode: ReviewMode, cx: &mut Context<Self>) {
        if self.speaking_locked() || self.speaking.current.is_none() {
            return;
        }
        let draft = self.value(crate::InputKey::SpeakingAnswerDraft, cx);
        let validation = if self.value(crate::InputKey::Reference, cx).trim().is_empty() {
            Err(anyhow::anyhow!("请先输入或提取题目文字"))
        } else if draft.trim().is_empty() {
            Err(anyhow::anyhow!("请先填写作答草稿"))
        } else {
            speaking::validate_answer_draft(&draft)
        };
        if let Err(error) = validation {
            self.report_status(FeedbackKind::Error, error.to_string());
        } else if self.speaking_dirty(cx) {
            self.persist_speaking_question(Some(mode), cx);
        } else {
            self.request_speaking_review(mode);
        }
        cx.notify();
    }

    fn request_speaking_review(&mut self, mode: ReviewMode) {
        if self.tasks.foreground.is_running() {
            self.report_status(
                FeedbackKind::Info,
                "草稿已保存，当前任务结束后可重新提交批改".into(),
            );
            return;
        }
        let Some(snapshot) = self.speaking.current.clone() else {
            return;
        };
        let label = format!("正在批改口语草稿「{}」…", snapshot.label());
        self.begin_scoped(TaskScope::Application, &label, move |lib, cancel, _| {
            let review = speaking::review_draft(&lib, &snapshot, mode, &cancel)?;
            Ok(Outcome::SpeakingReviewed(snapshot.id, review))
        });
        if self.tasks.foreground.is_running() {
            self.tasks.notice = Some(TaskNotice::new("口语草稿批改", &label));
        }
    }

    pub(super) fn finish_speaking_review(&mut self, id: &str, review: Review) {
        if let Some(question) = self
            .speaking
            .questions
            .iter_mut()
            .find(|question| question.id == id)
        {
            question.reviews.retain(|saved| saved.id != review.id);
            question.reviews.insert(0, review.clone());
        }
        if let Some(question) = self
            .speaking
            .current
            .as_mut()
            .filter(|question| question.id == id)
        {
            question.reviews.retain(|saved| saved.id != review.id);
            self.speaking.review_view.select_id(review.id.clone());
            question.reviews.insert(0, review);
            self.speaking.show_reviews = true;
            self.speaking
                .review_scroll
                .set_offset(point(px(0.), px(0.)));
        }
        self.report_status(FeedbackKind::Info, "口语批改已保存".into());
    }

    fn speaking_review_action(
        &mut self,
        action: ReviewAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.speaking.review_view.apply_local(&action) {
            if matches!(action, ReviewAction::Select(_)) {
                self.speaking
                    .review_scroll
                    .set_offset(point(px(0.), px(0.)));
            }
            cx.notify();
            return;
        }
        match action {
            ReviewAction::FollowUp(id) => {
                if let Some(review) = self
                    .speaking
                    .current
                    .as_ref()
                    .and_then(|question| question.reviews.iter().find(|review| review.id == id))
                {
                    let context = review.follow_up_context_for(ReviewSubject::Speaking);
                    writing_ui::quote_review(self, context, window, cx);
                }
            }
            ReviewAction::ApplyRevision(text) => {
                self.inputs
                    .textarea(crate::InputKey::SpeakingAnswerDraft)
                    .update(cx, |input, cx| input.replace_all(text, window, cx));
                self.schedule_speaking_draft_save(cx);
                self.report_status(
                    FeedbackKind::Info,
                    "已采纳建议稿到口语草稿，原提交快照仍保留在批改历史".into(),
                );
            }
            ReviewAction::SaveSkill(prefill) => {
                self.handle(
                    Action::Skill(crate::domains::skills::Command::NewPrefilled(prefill)),
                    window,
                    cx,
                );
            }
            ReviewAction::Select(_)
            | ReviewAction::ToggleSubmission
            | ReviewAction::ToggleNotes => {}
        }
        cx.notify();
    }

    fn remove_speaking_prompt(&mut self, cx: &mut Context<Self>) {
        if self.speaking_locked() || self.speaking_prompt_audio().is_none() {
            return;
        }
        self.stop_speaking_prompt();
        self.speaking.audio_edit = if self
            .speaking
            .current
            .as_ref()
            .is_some_and(|question| question.audio.is_some())
        {
            AudioEdit::Remove
        } else {
            AudioEdit::Keep
        };
        cx.notify();
    }

    fn toggle_speaking_library_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.speaking_locked() || self.speaking.current.is_none() {
            return;
        }
        self.speaking.linking_library_audio = !self.speaking.linking_library_audio;
        if self.speaking.linking_library_audio {
            self.speaking.library_audio_exists = self
                .audio
                .audios
                .iter()
                .map(|row| {
                    (
                        text(row, "id"),
                        Path::new(&text(row, "audio_uri")).is_file(),
                    )
                })
                .collect();
            self.set(crate::InputKey::SpeakingAudioSearch, "", window, cx);
            self.inputs[crate::InputKey::SpeakingAudioSearch]
                .update(cx, |input, cx| input.focus(window, cx));
        } else {
            self.stop_speaking_prompt();
            self.speaking.library_selected_ids.clear();
            self.speaking.library_audio_exists.clear();
        }
        cx.notify();
    }

    fn toggle_speaking_library_preview(&mut self, path: &Path, cx: &mut Context<Self>) {
        if self.recording.is_some() {
            return;
        }
        if !path.is_file() {
            self.report_status(
                FeedbackKind::Error,
                "这条音频的本地文件不存在，无法试听".into(),
            );
            cx.notify();
            return;
        }
        let playback = self.media.player.snapshot();
        let loaded = self.speaking_playback_matches(path, &playback);
        if loaded && !playback.paused && !playback.eof {
            self.media.player.set("pause", "yes");
        } else {
            self.media.open(
                PlaybackOwner::Speaking,
                path.to_path_buf(),
                0.,
                0.,
                false,
                PlaybackMode::Normal,
            );
        }
        cx.notify();
    }

    fn select_speaking_library_audio(
        &mut self,
        audio_id: String,
        path: PathBuf,
        name: String,
        subtitle_uri: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.speaking_locked() || self.speaking_prompt_audio().is_some() {
            return;
        }
        if !path.is_file() {
            self.report_status(
                FeedbackKind::Error,
                "这条音频的本地文件不存在，无法关联".into(),
            );
            cx.notify();
            return;
        }
        self.stop_speaking_prompt();
        if !self.speaking.library_skip_subtitles
            && self.value(crate::InputKey::Reference, cx).trim().is_empty()
            && let Some(sub_path) = subtitle_uri.as_deref()
            && let Some((text, translation)) = speaking::extract_subtitle_text(sub_path)
        {
            self.set(crate::InputKey::Reference, text.clone(), window, cx);
            self.speaking.translation = translation.map(|zh| (text, zh));
        }
        if self
            .value(crate::InputKey::SpeakingTitle, cx)
            .trim()
            .is_empty()
        {
            let title: String = name.trim().chars().take(256).collect();
            self.set(crate::InputKey::SpeakingTitle, title, window, cx);
        }
        self.speaking.audio_edit = AudioEdit::LinkLibrary {
            audio_id,
            path,
            name,
        };
        self.speaking.linking_library_audio = false;
        self.speaking.library_selected_ids.clear();
        cx.notify();
    }

    fn batch_import_speaking_library_audios(&mut self, cx: &mut Context<Self>) {
        if self.speaking_locked() || self.speaking.library_selected_ids.is_empty() {
            return;
        }
        let Some(group_id) = self
            .speaking
            .current
            .as_ref()
            .map(|question| question.group_id.clone())
        else {
            return;
        };
        let selected = self.speaking.library_selected_ids.clone();
        let mut rows: Vec<_> = self
            .audio
            .audios
            .iter()
            .filter(|row| selected.contains(&text(row, "id")))
            .cloned()
            .collect();
        rows.sort_by(|a, b| natural_cmp(&text(a, "name"), &text(b, "name")));
        let items: Vec<LibraryAudioImport> = rows
            .into_iter()
            .map(|row| {
                let sub = text(&row, "subtitle_uri");
                LibraryAudioImport {
                    audio_id: text(&row, "id"),
                    path: PathBuf::from(text(&row, "audio_uri")),
                    name: text(&row, "name"),
                    subtitle_uri: (!sub.trim().is_empty()).then(|| PathBuf::from(sub)),
                }
            })
            .collect();
        if items.is_empty() {
            self.speaking.library_selected_ids.clear();
            cx.notify();
            return;
        }
        let lib = self.lib.clone();
        let include_subtitles = !self.speaking.library_skip_subtitles;
        let cancel = process::cancel_token();
        self.stop_speaking_prompt();
        self.speaking.saving = true;
        let task = cx.background_executor().spawn(async move {
            speaking::import_from_library(&lib, &group_id, &items, include_subtitles, &cancel)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.speaking.saving = false;
                match result {
                    Ok(summary) => {
                        let created_count = summary.created.len();
                        for question in summary.created.into_iter().rev() {
                            if let Some(slot) = this
                                .speaking
                                .questions
                                .iter_mut()
                                .find(|saved| saved.id == question.id)
                            {
                                *slot = question;
                            } else {
                                this.speaking.questions.insert(0, question);
                            }
                        }
                        this.speaking.library_selected_ids.clear();
                        if created_count > 0 {
                            this.speaking.linking_library_audio = false;
                        }
                        let mut parts = Vec::new();
                        if created_count > 0 {
                            parts.push(format!("已批量导入 {created_count} 道口语题到本组"));
                        }
                        if summary.skipped_existing > 0 {
                            parts.push(format!("跳过 {} 条已在本组", summary.skipped_existing));
                        }
                        if !summary.errors.is_empty() {
                            parts.push(format!(
                                "失败 {} 条（{}）",
                                summary.errors.len(),
                                summary.errors[0]
                            ));
                        }
                        let kind = if !summary.errors.is_empty() && created_count == 0 {
                            FeedbackKind::Error
                        } else {
                            FeedbackKind::Info
                        };
                        this.report_status(
                            kind,
                            if parts.is_empty() {
                                "没有可导入的新音频".into()
                            } else {
                                parts.join(" · ")
                            },
                        );
                    }
                    Err(error) => {
                        this.report_status(
                            FeedbackKind::Error,
                            format!("批量导入口语题目失败：{error:#}"),
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_speaking_linked_audio(
        &mut self,
        audio_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.may_switch_speaking_question(cx) {
            return;
        }
        let Some(row) = self
            .audio
            .audios
            .iter()
            .find(|row| text(row, "id") == audio_id)
            .cloned()
        else {
            self.report_status(FeedbackKind::Error, "原音频已不在音频库中".into());
            cx.notify();
            return;
        };
        let group_id = text(&row, "practice_id");
        if !group_id.is_empty() {
            self.audio.practice_id = group_id;
            let _ = self
                .lib
                .set_setting("library_group", &self.audio.practice_id);
        }
        self.audio.library.selected = audio_id.clone();
        self.handle(Action::Audio(audio_id), window, cx);
    }

    fn speaking_prompt_audio(&self) -> Option<(&Path, String)> {
        match &self.speaking.audio_edit {
            AudioEdit::Keep => self
                .speaking
                .current
                .as_ref()?
                .audio
                .as_ref()
                .map(|audio| (audio.path.as_path(), audio.name.clone())),
            AudioEdit::Import(path) => Some((
                path,
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            )),
            AudioEdit::LinkLibrary { path, name, .. } => Some((path.as_path(), name.clone())),
            AudioEdit::Remove => None,
        }
    }

    fn speaking_prompt_source_audio_id(&self) -> Option<&str> {
        match &self.speaking.audio_edit {
            AudioEdit::Keep => self
                .speaking
                .current
                .as_ref()?
                .audio
                .as_ref()?
                .source_audio_id
                .as_deref(),
            AudioEdit::LinkLibrary { audio_id, .. } => Some(audio_id.as_str()),
            AudioEdit::Import(_) | AudioEdit::Remove => None,
        }
    }

    pub(super) fn poll_speaking_waveform(&mut self) -> bool {
        let path = (self.page == "speaking")
            .then(|| {
                self.speaking_prompt_audio()
                    .map(|(path, _)| path.to_owned())
            })
            .flatten();
        let waveform = &mut self.speaking.waveform;
        if waveform.path != path {
            *waveform = PromptWaveform::default();
            if let Some(path) = path {
                waveform.path = Some(path.clone());
                let lib = self.lib.clone();
                let cancel = process::cancel_token();
                let worker_cancel = cancel.clone();
                let (sender, receiver) = mpsc::channel();
                waveform.worker = Some((cancel, receiver));
                std::thread::spawn(move || {
                    let _ = sender.send(waveform::extract(&lib, &path, &worker_cancel));
                });
            }
            return true;
        }
        let Some((_, receiver)) = &waveform.worker else {
            return false;
        };
        waveform.result = Some(match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!("波形读取提前结束")),
        });
        waveform.worker = None;
        true
    }

    fn speaking_playback_matches(&self, path: &Path, snapshot: &Playback) -> bool {
        self.media.session.owner() == Some(&PlaybackOwner::Speaking)
            && self.media.session.path.as_deref() == Some(path)
            && self.media.matches_snapshot(snapshot)
    }

    fn seek_speaking_prompt(&mut self, path: &Path, time: f64) {
        if self.recording.is_some()
            || self
                .speaking_prompt_audio()
                .is_none_or(|(current, _)| current != path)
        {
            return;
        }
        let playback = self.media.player.snapshot();
        if self.speaking_playback_matches(path, &playback) && !playback.eof {
            self.media
                .player
                .command(["seek".into(), time.to_string(), "absolute+exact".into()]);
        } else {
            self.stop_speaking_prompt();
            self.speaking.waveform.start_at = time;
        }
    }

    pub(super) fn stop_speaking_prompt(&mut self) {
        if self.media.session.owner() == Some(&PlaybackOwner::Speaking) {
            self.media.player.set("pause", "yes");
            self.media.release();
            self.media.player.set("speed", self.media.rate);
        }
    }

    fn play_speaking_prompt(&mut self) -> Result<()> {
        ensure!(self.recording.is_none(), "请先停止作答录音");
        let (path, _) = self.speaking_prompt_audio().context("请先添加题目音频")?;
        ensure!(path.is_file(), "题目音频文件不存在，请重新添加");
        let playback = self.media.player.snapshot();
        if self.speaking_playback_matches(path, &playback) && !playback.eof {
            self.media.player.set("pause", "no");
            return Ok(());
        }
        let path = path.to_owned();
        let start = if self.speaking.waveform.path.as_deref() == Some(path.as_path()) {
            std::mem::take(&mut self.speaking.waveform.start_at)
        } else {
            0.
        };
        self.media.open(
            PlaybackOwner::Speaking,
            path,
            start,
            0.,
            false,
            PlaybackMode::Normal,
        );
        self.media
            .player
            .set("speed", self.speaking.rate.unwrap_or(1.));
        Ok(())
    }

    fn start_speaking_draft_audio(&mut self, cx: &mut Context<Self>) -> Result<()> {
        ensure!(self.data.tts_ready, "请先在音频页下载 Kokoro 模型");
        ensure!(
            !self.tasks.foreground.is_running(),
            "请先完成或取消当前任务再生成读音"
        );
        let text = self
            .inputs
            .textarea(crate::InputKey::SpeakingAnswerDraft)
            .read(cx)
            .value()
            .to_string();
        ensure!(!text.trim().is_empty(), "请先填写作答草稿");
        let voice = self.tts.voice;
        let speed = self.tts.speed;
        if let Some(path) = tts::cached_preview(&self.lib, &text, voice, speed) {
            self.play_speaking_draft_audio(path)?;
            self.report_status(FeedbackKind::Info, "正在播放草稿读音".into());
            return Ok(());
        }
        self.begin_scoped(
            TaskScope::Application,
            "正在生成草稿读音…",
            move |lib, cancel, _| {
                let path = tts::preview(&lib, &tts::model_dir(&lib), &text, voice, speed, &cancel)?;
                Ok(Outcome::SpeakingDraftAudio(path))
            },
        );
        if self.tasks.foreground.is_running() {
            self.tasks.notice = Some(TaskNotice::new(
                "口语草稿读音",
                "正在本机生成发音，首次加载模型需稍候…",
            ));
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn finish_speaking_draft_audio(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let current = self
            .inputs
            .textarea(crate::InputKey::SpeakingAnswerDraft)
            .read(cx)
            .value()
            .to_string();
        let expected = tts::preview_path(&self.lib, &current, self.tts.voice, self.tts.speed);
        if expected != path {
            self.report_status(
                FeedbackKind::Info,
                "草稿读音已生成，但作答或音色已变化，可重新生成".into(),
            );
            return;
        }
        self.report_status(FeedbackKind::Info, "草稿读音已生成".into());
        if let Err(error) = self.play_speaking_draft_audio(path) {
            self.report_status(FeedbackKind::Error, format!("播放草稿读音失败：{error:#}"));
        }
    }

    fn play_speaking_draft_audio(&mut self, path: PathBuf) -> Result<()> {
        ensure!(self.recording.is_none(), "请先停止作答录音");
        ensure!(path.is_file(), "草稿读音文件不存在，请重新生成");
        let playback = self.media.player.snapshot();
        if self.speaking_playback_matches(&path, &playback) {
            let at_end = playback.eof
                || (playback.duration > 0. && playback.position >= playback.duration - 0.15);
            if at_end {
                self.media.open(
                    PlaybackOwner::Speaking,
                    path,
                    0.,
                    0.,
                    false,
                    PlaybackMode::Normal,
                );
            } else if playback.paused {
                self.media.player.set("pause", "no");
            } else {
                self.media.player.set("pause", "yes");
            }
        } else {
            self.media.open(
                PlaybackOwner::Speaking,
                path,
                0.,
                0.,
                false,
                PlaybackMode::Normal,
            );
        }
        self.media.player.set("speed", 1.);
        Ok(())
    }

    fn replay_speaking_draft_audio(&mut self, path: PathBuf) -> Result<()> {
        ensure!(self.recording.is_none(), "请先停止作答录音");
        ensure!(path.is_file(), "草稿读音文件不存在，请重新生成");
        self.media.open(
            PlaybackOwner::Speaking,
            path,
            0.,
            0.,
            false,
            PlaybackMode::Normal,
        );
        self.media.player.set("speed", 1.);
        Ok(())
    }

    fn seek_speaking_draft_audio(&mut self, path: &Path, time: f64) -> Result<()> {
        ensure!(self.recording.is_none(), "请先停止作答录音");
        ensure!(path.is_file(), "草稿读音文件不存在，请重新生成");
        let playback = self.media.player.snapshot();
        if self.speaking_playback_matches(path, &playback) && !playback.eof {
            self.media.player.command([
                "seek".into(),
                time.max(0.).to_string(),
                "absolute+exact".into(),
            ]);
        } else {
            self.media.open(
                PlaybackOwner::Speaking,
                path.to_path_buf(),
                time.max(0.),
                0.,
                false,
                PlaybackMode::Normal,
            );
            self.media.player.set("speed", 1.);
        }
        Ok(())
    }

    fn set_speaking_rate(&mut self, rate: f64, cx: &mut Context<Self>) {
        self.speaking.rate = Some(rate);
        if self.media.session.owner() == Some(&PlaybackOwner::Speaking) {
            self.media.player.set("speed", rate);
        }
        if let Err(error) = self
            .lib
            .set_setting("speaking_prompt_rate", &rate.to_string())
        {
            self.report_status(FeedbackKind::Error, format!("保存口语倍速失败：{error:#}"));
        }
        cx.notify();
    }

    fn speaking_rate_picker(&self, cx: &Context<Self>) -> impl IntoElement {
        let current = self.speaking.rate.unwrap_or(1.);
        let owner = cx.entity().downgrade();
        Button::new("speaking-prompt-rate")
            .small()
            .outline()
            .label(format!("{current}× ▾"))
            .tooltip("题目音频播放速度")
            .dropdown_menu(move |mut menu, _, _| {
                for rate in SPEAKING_RATES {
                    let owner = owner.clone();
                    menu = menu.item(
                        PopupMenuItem::new(format!("{rate}×"))
                            .checked(rate == current)
                            .on_click(move |_, _, cx| {
                                let _ =
                                    owner.update(cx, |this, cx| this.set_speaking_rate(rate, cx));
                            }),
                    );
                }
                menu
            })
    }

    fn speaking_translation(&self, cx: &App) -> Option<&str> {
        let (source, text) = self.speaking.translation.as_ref()?;
        (self
            .inputs
            .textarea(crate::InputKey::Reference)
            .read(cx)
            .value()
            .as_ref()
            == source)
            .then_some(text.as_str())
    }

    fn start_speaking_text_task(&mut self, translate: bool, cx: &mut Context<Self>) {
        if self.speaking_locked() {
            return;
        }
        let Some(id) = self
            .speaking
            .current
            .as_ref()
            .map(|question| question.id.clone())
        else {
            return;
        };
        let title;
        if translate {
            let source = self.value(crate::InputKey::Reference, cx);
            if source.trim().is_empty() {
                return;
            }
            title = "翻译口语题目";
            self.begin_scoped(
                TaskScope::Application,
                "正在翻译口语题目…",
                move |lib, cancel, _| {
                    let text = speaking::translate_prompt(&lib, &source, &cancel)?;
                    Ok(Outcome::SpeakingTextReady(
                        id,
                        PromptText::Translation { source, text },
                    ))
                },
            );
        } else {
            let Some((path, _)) = self.speaking_prompt_audio() else {
                return;
            };
            let path = path.to_owned();
            self.stop_speaking_prompt();
            title = "转写题目音频";
            self.begin_scoped(
                TaskScope::Application,
                "正在转写题目音频…",
                move |lib, cancel, _| {
                    let text = speaking::transcribe_prompt(&lib, &path, &cancel)?;
                    Ok(Outcome::SpeakingTextReady(id, PromptText::Transcript(text)))
                },
            );
        }
        if self.tasks.foreground.is_running() {
            self.tasks.notice = Some(TaskNotice::new(title, "结果将显示在对应题目中"));
        }
        cx.notify();
    }

    pub(super) fn finish_speaking_text(
        &mut self,
        id: String,
        result: PromptText,
        cancelled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if cancelled {
            self.report_status(FeedbackKind::Info, "已取消".into());
            return;
        }
        if self
            .speaking
            .current
            .as_ref()
            .is_none_or(|question| question.id != id)
        {
            self.report_status(
                FeedbackKind::Info,
                "题目已切换，请在当前题目重新操作".into(),
            );
            return;
        }
        match result {
            PromptText::Transcript(text) => {
                if self.value(crate::InputKey::Reference, cx) != text {
                    self.speaking.translation = None;
                    self.set(crate::InputKey::Reference, text, window, cx);
                }
            }
            PromptText::ImageText(text) => {
                if self.page != "speaking" {
                    return;
                }
                let existing = self.value(crate::InputKey::Reference, cx);
                let draft = if existing.trim().is_empty() {
                    text.trim().to_owned()
                } else {
                    format!("{}\n\n{}", existing.trim_end(), text.trim())
                };
                if draft.chars().count() > speaking::MAX_QUESTION_TEXT_CHARS {
                    self.report_status(
                        FeedbackKind::Error,
                        "识别后的题目超过 30,000 字符，原题面已保留".into(),
                    );
                    return;
                }
                self.set(crate::InputKey::Reference, draft, window, cx);
                self.inputs
                    .textarea(crate::InputKey::Reference)
                    .update(cx, |input, cx| input.focus(window, cx));
                self.report_status(
                    FeedbackKind::Info,
                    "图片文字已填入题面，可修改后保存".into(),
                );
                cx.notify();
                return;
            }
            PromptText::Translation { source, text } => {
                if self.value(crate::InputKey::Reference, cx) != source {
                    return;
                }
                let saved_text = self
                    .speaking
                    .current
                    .as_ref()
                    .is_some_and(|q| q.text == source);
                self.speaking.translation = Some((source, text));
                if !saved_text {
                    cx.notify();
                    return;
                }
            }
        }
        if self.speaking_dirty(cx) {
            self.save_speaking_question(cx);
        }
        cx.notify();
    }

    pub(super) fn prepare_speaking_group_check(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let group_id = self
            .speaking
            .current
            .as_ref()
            .context("请先选择题目的分组")?
            .group_id
            .clone();
        let group = self
            .speaking
            .groups
            .iter()
            .find(|group| group.id == group_id)
            .cloned()
            .context("口语分组不存在，请刷新后重试")?;
        let text = speaking::group_review_context(&group, &self.speaking.questions)?;
        self.add_assistant_reference(
            clarora_gpui::assistant::Reference {
                text,
                ..Default::default()
            },
            window,
            cx,
        )?;
        self.set(
            crate::InputKey::Question,
            speaking::GROUP_REVIEW_PROMPT,
            window,
            cx,
        );
        self.inputs
            .textarea(crate::InputKey::Question)
            .update(cx, |state, cx| state.focus(window, cx));
        self.report_status(
            FeedbackKind::Info,
            "已加入整组作答引用并填好批改要求，确认后可发送".into(),
        );
        Ok(())
    }

    fn start_speaking_group_tags(&mut self, group_id: String, cx: &mut Context<Self>) {
        if self.speaking_locked() {
            return;
        }
        self.begin_scoped(
            TaskScope::Application,
            "正在生成口语分组标签…",
            move |lib, cancel, _| {
                let tags = speaking::suggest_group_tags(&lib, &group_id, &cancel)?;
                Ok(Outcome::SpeakingGroupTagsReady(group_id, tags))
            },
        );
        if self.tasks.foreground.is_running() {
            self.tasks.notice = Some(TaskNotice::new(
                "AI 生成分组标签",
                "正在归纳本组已转写的音频主题…",
            ));
        }
        cx.notify();
    }

    pub(super) fn finish_speaking_group_tags(
        &mut self,
        group_id: &str,
        tags: &[String],
        cancelled: bool,
    ) {
        if cancelled {
            self.report_status(FeedbackKind::Info, "已取消生成分组标签".into());
            return;
        }
        match speaking::merge_group_tags(&self.lib, group_id, tags) {
            Ok((group, added)) => {
                let name = group.name.clone();
                self.update_speaking_group(group);
                let message = if added > 0 {
                    format!("已为「{name}」添加 {added} 个标签")
                } else {
                    format!("「{name}」没有可添加的新标签")
                };
                self.report_status(FeedbackKind::Info, message);
            }
            Err(error) => {
                self.report_status(FeedbackKind::Error, format!("保存分组标签失败：{error:#}"))
            }
        }
    }

    fn update_speaking_group(&mut self, group: Group) {
        if let Some(current) = self
            .speaking
            .groups
            .iter_mut()
            .find(|item| item.id == group.id)
        {
            *current = group;
        }
    }

    fn edit_speaking_group_tag(
        &mut self,
        group_id: &str,
        tag: &str,
        add: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.speaking_locked()
            || self
                .speaking
                .current
                .as_ref()
                .is_none_or(|question| question.group_id != group_id)
        {
            return;
        }
        match speaking::edit_group_tag(&self.lib, group_id, tag, add) {
            Ok(group) => {
                self.update_speaking_group(group);
                if add {
                    self.set(crate::InputKey::SpeakingGroupTag, "", window, cx);
                }
                if self.speaking_tag_filter().is_none() {
                    self.speaking.tag_filter = None;
                }
            }
            Err(error) => self.report_status(FeedbackKind::Error, error.to_string()),
        }
        cx.notify();
    }

    fn speaking_tag_filter(&self) -> Option<&str> {
        let filter = self.speaking.tag_filter.as_deref()?;
        self.speaking
            .groups
            .iter()
            .any(|group| {
                group
                    .tags
                    .iter()
                    .any(|tag| tag.eq_ignore_ascii_case(filter))
            })
            .then_some(filter)
    }

    fn speaking_group_tags(
        &self,
        group: &Group,
        locked: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let ai_group = group.id.clone();
        let has_transcripts = self
            .speaking
            .questions
            .iter()
            .any(|question| question.group_id == group.id && question.has_audio_transcript());
        let group_id = group.id.clone();
        let mut tags = div().flex().flex_wrap().items_center().gap_2().child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child("分组标签"),
        );
        for (index, tag) in group.tags.iter().enumerate() {
            let group_id = group.id.clone();
            let tag = tag.clone();
            tags = tags.child(
                Button::new(SharedString::from(format!(
                    "speaking-remove-group-tag-{index}"
                )))
                .small()
                .outline()
                .label(format!("#{tag}  ×"))
                .tooltip("移除这个标签")
                .disabled(locked)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.edit_speaking_group_tag(&group_id, &tag, false, window, cx);
                })),
            );
        }
        tags.child(
            div().w(px(164.)).max_w_full().child(
                Input::new(&self.inputs[crate::InputKey::SpeakingGroupTag]).disabled(locked),
            ),
        )
        .child(
            Button::new("speaking-add-group-tag")
                .small()
                .outline()
                .label("添加标签")
                .disabled(locked)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let tag = this.value(crate::InputKey::SpeakingGroupTag, cx);
                    if !tag.trim().is_empty() {
                        this.edit_speaking_group_tag(&group_id, &tag, true, window, cx);
                    }
                })),
        )
        .child(
            Button::new("speaking-generate-group-tags")
                .small()
                .outline()
                .label("✦ AI 生成标签")
                .tooltip(if has_transcripts {
                    "发送本组已转写的音频文字，归纳主题并追加新标签"
                } else {
                    "请先转写本组的题目音频"
                })
                .disabled(locked || !has_transcripts)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.start_speaking_group_tags(ai_group.clone(), cx);
                })),
        )
    }
}

mod views;

fn speaking_result_body(id: &'static str, text: &str) -> impl IntoElement {
    div()
        .id(id)
        .min_w_0()
        .max_h(px(216.))
        .overflow_y_scroll()
        .whitespace_normal()
        .child(text.to_owned())
}

#[cfg(feature = "probes")]
#[path = "../probes/speaking_ui_probe.rs"]
pub(super) mod probe;
