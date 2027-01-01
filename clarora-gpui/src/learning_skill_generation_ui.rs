//! Learning Skill extraction flow: source selection, off-thread LLM calls and
//! preview/confirmation. The model never writes directly; saving goes through
//! the regular SkillBook upsert only after an explicit confirmation.
use super::*;
use clarora_gpui::learning_skill_extract::{
    self, MAX_INPUT_CHARS, MAX_INPUT_SOURCES, Source, SourceKind,
};
use clarora_gpui::learning_skills::Skill;
use gpui_component::StyledExt;
use gpui_component::checkbox::Checkbox;

const MODAL_SOURCE_PREVIEW_CHARS: usize = 900;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    Selection,
    Library,
    Chat,
}

enum Mode {
    Closed,
    LoadingSources {
        request_id: u64,
        root: PathBuf,
    },
    Sources {
        origin: Origin,
        sources: Vec<Source>,
        selected: Vec<bool>,
        only_unextracted: bool,
        active_kind: Option<SourceKind>,
        status: String,
        status_error: bool,
    },
    Extracting {
        request_id: u64,
        root: PathBuf,
        origin: Origin,
        sources: Vec<Source>,
        selected: Vec<bool>,
        only_unextracted: bool,
        active_kind: Option<SourceKind>,
    },
    Preview {
        root: PathBuf,
        drafts: Vec<Skill>,
        selected: usize,
        saved: Vec<bool>,
        target_id: Option<String>,
        status: String,
        status_error: bool,
        origin: Origin,
        sources: Vec<Source>,
        source_selected: Vec<bool>,
        only_unextracted: bool,
        active_kind: Option<SourceKind>,
    },
}

struct RewriteJob {
    root: PathBuf,
    draft_index: usize,
    cancel: Cancel,
    rx: mpsc::Receiver<std::result::Result<Skill, String>>,
}

pub(super) struct State {
    mode: Mode,
    /// Whether the selection/preview modal is on screen. Background
    /// extraction keeps its `Extracting` mode but hides the modal.
    visible: bool,
    next_request_id: u64,
    rules_open: bool,
    rewrite: Option<RewriteJob>,
}

impl State {
    pub(super) fn new() -> Self {
        Self {
            mode: Mode::Closed,
            visible: false,
            next_request_id: 1,
            rules_open: false,
            rewrite: None,
        }
    }

    #[cfg(feature = "probes")]
    pub(super) fn rules_open(&self) -> bool {
        self.rules_open
    }

    pub(super) fn rewrite_running(&self) -> bool {
        self.rewrite.is_some()
    }

    fn request_id(&mut self) -> u64 {
        let id = self.next_request_id;
        self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
        id
    }

    pub(super) fn is_open(&self) -> bool {
        self.visible && !matches!(self.mode, Mode::Closed)
    }

    pub(super) fn has_pending_drafts(&self) -> bool {
        matches!(
            &self.mode,
            Mode::Preview { drafts, saved, .. }
                if drafts
                    .iter()
                    .enumerate()
                    .any(|(index, _)| !saved.get(index).copied().unwrap_or(false))
        )
    }

    pub(super) fn reopen_notice_label(&self, ui: UiLang) -> Option<&'static str> {
        match &self.mode {
            Mode::Preview { .. } => Some(ui.text("查看草稿", "Ver borradores")),
            Mode::Sources { .. } => Some(ui.text("查看资料", "Ver materiales")),
            _ => None,
        }
    }

    #[cfg(feature = "probes")]
    pub(super) fn pending_sources_selection(&self) -> Option<(usize, usize)> {
        match &self.mode {
            Mode::Sources {
                sources, selected, ..
            } => Some((
                sources.len(),
                selected.iter().filter(|checked| **checked).count(),
            )),
            _ => None,
        }
    }
}

fn kind_label(ui: UiLang, kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Selection => ui.text("划选文字", "Texto seleccionado"),
        SourceKind::Chat => ui.text("学习助手问答", "Preguntas y respuestas"),
        SourceKind::FavoriteCard => ui.text("收藏闪卡", "Tarjetas favoritas"),
        SourceKind::Annotation => ui.text("批注", "Anotaciones"),
        SourceKind::Note => ui.text("笔记", "Notas"),
    }
}

fn body_preview(body: &str) -> String {
    let mut chars = body.chars();
    let mut output = chars
        .by_ref()
        .take(MODAL_SOURCE_PREVIEW_CHARS)
        .collect::<String>();
    if chars.next().is_some() {
        output.push('…');
    }
    output
}

fn source_kinds(sources: &[Source]) -> Vec<SourceKind> {
    [
        SourceKind::Selection,
        SourceKind::FavoriteCard,
        SourceKind::Annotation,
        SourceKind::Note,
        SourceKind::Chat,
    ]
    .into_iter()
    .filter(|kind| sources.iter().any(|source| source.kind == *kind))
    .collect()
}

fn source_kind_from_tag(tag: &str) -> Option<SourceKind> {
    match tag.trim() {
        "selection" => Some(SourceKind::Selection),
        "chat" => Some(SourceKind::Chat),
        "favorite_card" => Some(SourceKind::FavoriteCard),
        "annotation" => Some(SourceKind::Annotation),
        "note" => Some(SourceKind::Note),
        _ => None,
    }
}

fn source_was_extracted(source: &Source, skills: &[Skill]) -> bool {
    let label = source.label.trim();
    !label.is_empty()
        && skills.iter().any(|skill| {
            skill
                .sources
                .iter()
                .any(|extracted| extracted.trim() == label)
        })
}

fn source_visible(
    source: &Source,
    only_unextracted: bool,
    active_kind: Option<SourceKind>,
    skills: &[Skill],
) -> bool {
    active_kind.is_none_or(|kind| source.kind == kind)
        && (!only_unextracted || !source_was_extracted(source, skills))
}

fn enforce_sources_filter(
    sources: &[Source],
    only_unextracted: &mut bool,
    active_kind: Option<SourceKind>,
    skills: &[Skill],
) {
    if *only_unextracted
        && !sources
            .iter()
            .any(|source| source_visible(source, true, active_kind, skills))
    {
        *only_unextracted = false;
    }
}

impl AppView {
    pub(super) fn learning_skill_generation_start_materials(&mut self, cx: &mut Context<Self>) {
        if self.tasks.learning_skill.is_running() {
            if matches!(self.learning_skill_generation.mode, Mode::Extracting { .. }) {
                self.learning_skill_generation.visible = true;
            }
            self.report_status(
                FeedbackKind::Error,
                self.ui_lang
                    .text(
                        "正在后台提炼 Skill，请稍候",
                        "Hay una extracción de Skills en segundo plano en curso.",
                    )
                    .into(),
            );
            cx.notify();
            return;
        }
        if self.learning_skill_generation.has_pending_drafts() {
            self.learning_skill_generation.visible = true;
            self.report_status(
                FeedbackKind::Info,
                self.ui_lang
                    .text(
                        "请先处理已生成的 Skill 草稿",
                        "Revisa primero los borradores de Skill ya generados.",
                    )
                    .into(),
            );
            cx.notify();
            return;
        }
        if self.tasks.foreground.is_running() {
            self.report_status(
                FeedbackKind::Error,
                self.ui_lang
                    .text(
                        "已有任务正在执行，请完成或取消后重试",
                        "Ya hay una tarea en curso. Termínala o cancélala antes de reintentar.",
                    )
                    .into(),
            );
            cx.notify();
            return;
        }
        let request_id = self.learning_skill_generation.request_id();
        let root = self.lib.root.clone();
        self.tasks.skill_notice = None;
        self.learning_skill_generation.mode = Mode::LoadingSources {
            request_id,
            root: root.clone(),
        };
        self.learning_skill_generation.visible = true;
        let label = self
            .ui_lang
            .text("正在读取可提炼资料…", "Cargando materiales para extraer…");
        let task_root = root.clone();
        let started = self.begin_scoped(TaskScope::Application, label, move |lib, cancel, _| {
            let result = if lib.root != task_root {
                Err("资料库已切换".to_string())
            } else if cancel.load(Ordering::SeqCst) {
                Err("已取消".to_string())
            } else {
                learning_skill_extract::collect(&lib).map_err(|error| format!("{error:#}"))
            };
            let result = if cancel.load(Ordering::SeqCst) {
                Err("已取消".to_string())
            } else {
                result
            };
            Ok(Outcome::LearningSkillSources {
                request_id,
                root: task_root,
                result,
            })
        });
        if !started {
            self.learning_skill_generation.mode = Mode::Closed;
        }
        cx.notify();
    }

    pub(super) fn learning_skill_generation_start_chat(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let history = &self.chat.history;
        let message = history.get(index).context("回答不存在")?;
        ensure!(message["role"] == "assistant", "只能提炼已完成的回答");
        let answer = message["content"].as_str().unwrap_or_default();
        ensure!(!answer.trim().is_empty(), "回答没有可提炼的正文");
        let question = if index > 0 && history[index - 1]["role"] == "user" {
            history[index - 1]["content"].as_str().unwrap_or_default()
        } else {
            ""
        };
        let source = Source::chat(&self.chat.id, question, answer);
        self.start_learning_skill_extraction(
            Origin::Chat,
            vec![source],
            vec![true],
            false,
            None,
            cx,
        )
    }

    pub(super) fn extract_selected_text(
        &mut self,
        selection: String,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let body = selection.trim();
        ensure!(!body.is_empty(), "请先划选文字");
        let label = format!(
            "{} · {}",
            kind_label(self.ui_lang, SourceKind::Selection),
            body.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(48)
                .collect::<String>()
        );
        let source = Source::new(SourceKind::Selection, clarora_gpui::data::id(), label, body);
        self.start_learning_skill_extraction(
            Origin::Selection,
            vec![source],
            vec![true],
            false,
            None,
            cx,
        )
    }
    fn start_learning_skill_extraction(
        &mut self,
        origin: Origin,
        sources: Vec<Source>,
        selected: Vec<bool>,
        only_unextracted: bool,
        active_kind: Option<SourceKind>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let ui = self.ui_lang;
        // Protect any active background extraction or unprocessed drafts before
        // validation errors can overwrite the mode through sources_error.
        if self.learning_skill_generation.has_pending_drafts() {
            self.learning_skill_generation.visible = true;
            let message = ui
                .text(
                    "请先处理已生成的 Skill 草稿",
                    "Revisa primero los borradores de Skill ya generados.",
                )
                .to_string();
            self.report_status(FeedbackKind::Error, message.clone());
            cx.notify();
            return Err(anyhow::anyhow!(message));
        }
        if self.tasks.learning_skill.is_running() {
            let message = ui
                .text(
                    "已有 Skill 提炼任务在后台运行，请稍候",
                    "Ya hay una extracción de Skills en segundo plano en curso.",
                )
                .to_string();
            self.report_status(FeedbackKind::Error, message.clone());
            cx.notify();
            return Err(anyhow::anyhow!(message));
        }
        let chosen = sources
            .iter()
            .zip(selected.iter())
            .filter(|(_, checked)| **checked)
            .map(|(source, _)| source.clone())
            .collect::<Vec<_>>();
        if chosen.is_empty() {
            let message = ui
                .text("请至少选择一条来源", "Selecciona al menos una fuente")
                .to_string();
            return self.learning_skill_sources_error(
                origin,
                sources,
                selected,
                only_unextracted,
                active_kind,
                message,
                cx,
            );
        }
        if chosen.len() > MAX_INPUT_SOURCES {
            let message = match ui {
                UiLang::Zh => format!("每次最多选择 {MAX_INPUT_SOURCES} 条来源"),
                UiLang::Es => format!("Máximo {MAX_INPUT_SOURCES} fuentes por vez"),
            };
            return self.learning_skill_sources_error(
                origin,
                sources,
                selected,
                only_unextracted,
                active_kind,
                message,
                cx,
            );
        }
        if chosen.iter().any(|source| source.body.trim().is_empty()) {
            let message = ui
                .text(
                    "所选来源没有可用正文，请选择有正文的来源",
                    "Las fuentes elegidas no tienen texto utilizable; elige fuentes con texto.",
                )
                .to_string();
            return self.learning_skill_sources_error(
                origin,
                sources,
                selected,
                only_unextracted,
                active_kind,
                message,
                cx,
            );
        }
        let total_chars = chosen.iter().fold(0usize, |sum, source| {
            sum.saturating_add(source.body.chars().count())
        });
        if total_chars > MAX_INPUT_CHARS {
            let message = match ui {
                UiLang::Zh => format!(
                    "所选来源超过 {MAX_INPUT_CHARS} 字符（当前 {total_chars}），请减少来源或截取正文"
                ),
                UiLang::Es => format!(
                    "Las fuentes superan {MAX_INPUT_CHARS} caracteres (actuales: {total_chars}); reduce fuentes o recorta el texto"
                ),
            };
            return self.learning_skill_sources_error(
                origin,
                sources,
                selected,
                only_unextracted,
                active_kind,
                message,
                cx,
            );
        }
        let request_id = self.learning_skill_generation.request_id();
        let root = self.lib.root.clone();
        self.learning_skill_generation.mode = Mode::Extracting {
            request_id,
            root: root.clone(),
            origin,
            sources: sources.clone(),
            selected: selected.clone(),
            only_unextracted,
            active_kind,
        };
        self.learning_skill_generation.visible = false;
        let label = ui.text("正在提炼学习 Skill…", "Extrayendo Skills de estudio…");
        let task_root = root.clone();
        let lib = self.lib.clone();
        let spawn_result =
            self.tasks
                .learning_skill
                .spawn(TaskScope::Application, move |cancel, _| {
                    let result = if lib.root != task_root {
                        Err("资料库已切换".to_string())
                    } else if cancel.load(Ordering::SeqCst) {
                        Err("已取消".to_string())
                    } else {
                        match learning_skill_extract::extract(&lib, &chosen, &cancel) {
                            Ok(drafts) => Ok(drafts),
                            Err(error) => Err(format!("{error:#}")),
                        }
                    };
                    let result = if cancel.load(Ordering::SeqCst) {
                        Err("已取消".to_string())
                    } else {
                        result
                    };
                    Ok(Outcome::LearningSkillDrafts {
                        request_id,
                        root: task_root,
                        result,
                    })
                });
        if let Err(error) = spawn_result {
            let message = ui
                .text("无法启动提炼任务", "No se pudo iniciar la extracción")
                .to_string();
            self.learning_skill_generation.mode = Mode::Sources {
                origin,
                sources,
                selected,
                only_unextracted,
                active_kind,
                status: format!("{message}：{error:#}"),
                status_error: true,
            };
            self.learning_skill_generation.visible = true;
            self.tasks.skill_notice = None;
            self.report_status(FeedbackKind::Error, format!("{message}：{error:#}"));
        } else {
            self.tasks.skill_notice = Some(TaskNotice::new(
                "提炼学习 Skill",
                "正在后台生成 Skill 草稿，可继续学习其它内容；完成后点击「查看草稿」预览并保存。",
            ));
            self.report_status(FeedbackKind::Progress, label.into());
        }
        cx.notify();
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn learning_skill_sources_error(
        &mut self,
        origin: Origin,
        sources: Vec<Source>,
        selected: Vec<bool>,
        only_unextracted: bool,
        active_kind: Option<SourceKind>,
        message: String,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.learning_skill_generation.mode = Mode::Sources {
            origin,
            sources,
            selected,
            only_unextracted,
            active_kind,
            status: message.clone(),
            status_error: true,
        };
        self.learning_skill_generation.visible = true;
        self.report_status(FeedbackKind::Error, message.clone());
        cx.notify();
        Err(anyhow::anyhow!(message))
    }

    pub(super) fn learning_skill_generation_toggle_source(
        &mut self,
        index: usize,
        checked: bool,
        cx: &mut Context<Self>,
    ) {
        if let Mode::Sources {
            selected,
            status,
            status_error,
            ..
        } = &mut self.learning_skill_generation.mode
            && let Some(slot) = selected.get_mut(index)
        {
            *slot = checked;
            status.clear();
            *status_error = false;
            cx.notify();
        }
    }

    pub(super) fn learning_skill_generation_set_kind_filter(
        &mut self,
        tag: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let active_kind = tag.and_then(source_kind_from_tag);
        let skills = self.learning_skills.book.skills().to_vec();
        if let Mode::Sources {
            sources,
            only_unextracted,
            active_kind: current_kind,
            status,
            status_error,
            ..
        } = &mut self.learning_skill_generation.mode
        {
            *current_kind = active_kind;
            enforce_sources_filter(sources, only_unextracted, *current_kind, &skills);
            status.clear();
            *status_error = false;
            cx.notify();
        }
    }

    pub(super) fn learning_skill_generation_set_only_unextracted(
        &mut self,
        only: bool,
        cx: &mut Context<Self>,
    ) {
        let skills = self.learning_skills.book.skills().to_vec();
        if let Mode::Sources {
            sources,
            only_unextracted,
            active_kind,
            status,
            status_error,
            ..
        } = &mut self.learning_skill_generation.mode
        {
            *only_unextracted = only;
            enforce_sources_filter(sources, only_unextracted, *active_kind, &skills);
            status.clear();
            *status_error = false;
            cx.notify();
        }
    }

    pub(super) fn learning_skill_generation_clear_selected(&mut self, cx: &mut Context<Self>) {
        if let Mode::Sources {
            selected,
            status,
            status_error,
            ..
        } = &mut self.learning_skill_generation.mode
        {
            selected.fill(false);
            status.clear();
            *status_error = false;
            cx.notify();
        }
    }

    pub(super) fn learning_skill_generation_select_category(
        &mut self,
        tag: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = source_kind_from_tag(tag) else {
            return;
        };
        let skills = self.learning_skills.book.skills().to_vec();
        if let Mode::Sources {
            sources,
            selected,
            only_unextracted,
            active_kind,
            status,
            status_error,
            ..
        } = &mut self.learning_skill_generation.mode
        {
            let mut count = selected.iter().filter(|checked| **checked).count();
            let mut chars = sources
                .iter()
                .zip(selected.iter())
                .filter(|(_, checked)| **checked)
                .fold(0usize, |sum, (source, _)| {
                    sum.saturating_add(source.body.chars().count())
                });
            for (source, slot) in sources.iter().zip(selected.iter_mut()) {
                if source.kind != kind
                    || !source_visible(source, *only_unextracted, *active_kind, &skills)
                    || *slot
                    || source.body.trim().is_empty()
                {
                    continue;
                }
                if count >= MAX_INPUT_SOURCES {
                    break;
                }
                let source_chars = source.body.chars().count();
                if chars.saturating_add(source_chars) > MAX_INPUT_CHARS {
                    break;
                }
                *slot = true;
                count += 1;
                chars = chars.saturating_add(source_chars);
            }
            status.clear();
            *status_error = false;
            cx.notify();
        }
    }

    fn set_preview_status(&mut self, message: String, is_error: bool) {
        if let Mode::Preview {
            status,
            status_error,
            ..
        } = &mut self.learning_skill_generation.mode
        {
            *status = message;
            *status_error = is_error;
        }
    }

    fn cancel_skill_rewrite(&mut self) -> bool {
        if let Some(job) = self.learning_skill_generation.rewrite.take() {
            job.cancel.store(true, Ordering::SeqCst);
            true
        } else {
            false
        }
    }

    pub(super) fn learning_skill_generation_toggle_rules(&mut self, cx: &mut Context<Self>) {
        self.learning_skill_generation.rules_open = !self.learning_skill_generation.rules_open;
        cx.notify();
    }

    pub(super) fn learning_skill_generation_promote_feedback(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let feedback = self.value(InputKey::SkillRewriteFeedback, cx);
        let feedback = feedback.trim().to_string();
        if feedback.is_empty() {
            let message = self
                .ui_lang
                .text("请先填写要沉淀的修改意见", "Escribe primero una sugerencia")
                .to_string();
            self.set_preview_status(message.clone(), true);
            self.report_status(FeedbackKind::Error, message);
            cx.notify();
            return Ok(());
        }
        let stored = learning_skill_extract::append_feedback_to_constraints(&self.lib, &feedback)?;
        self.set(InputKey::SkillPromptConstraints, stored, window, cx);
        let message = self
            .ui_lang
            .text("已加入默认规则", "Añadido a las reglas predeterminadas")
            .to_string();
        self.set_preview_status(message.clone(), false);
        self.report_status(FeedbackKind::Info, message);
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_generation_rewrite_draft(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if self.cancel_skill_rewrite() {
            let message = self
                .ui_lang
                .text("已取消重写", "Reescritura cancelada")
                .to_string();
            self.set_preview_status(message, false);
            cx.notify();
            return Ok(());
        }
        let (root, draft_index, draft, target_id, sources, source_selected) =
            match &self.learning_skill_generation.mode {
                Mode::Preview {
                    root,
                    drafts,
                    selected,
                    target_id,
                    sources,
                    source_selected,
                    ..
                } => {
                    let Some(draft) = drafts.get(*selected).cloned() else {
                        return Ok(());
                    };
                    (
                        root.clone(),
                        *selected,
                        draft,
                        target_id.clone(),
                        sources.clone(),
                        source_selected.clone(),
                    )
                }
                _ => return Ok(()),
            };
        let ui = self.ui_lang;
        if self.lib.root != root {
            let message = ui
                .text(
                    "资料库已切换，请重新提炼",
                    "La biblioteca cambió; vuelve a extraer.",
                )
                .to_string();
            self.set_preview_status(message.clone(), true);
            cx.notify();
            return Err(anyhow::anyhow!(message));
        }
        let target_existing = if let Some(id) = target_id {
            let Some(target) = self
                .learning_skills
                .book
                .skills()
                .iter()
                .find(|skill| skill.id == id)
                .cloned()
            else {
                let message = ui
                    .text(
                        "目标 Skill 已删除，请选择其他目标或新建",
                        "La Skill de destino se eliminó; elige otra o crea una nueva.",
                    )
                    .to_string();
                self.set_preview_status(message.clone(), true);
                cx.notify();
                return Err(anyhow::anyhow!(message));
            };
            Some(target)
        } else {
            None
        };
        let feedback = self.value(InputKey::SkillRewriteFeedback, cx);
        let feedback = feedback.trim().to_string();
        if feedback.is_empty() {
            let message = ui
                .text(
                    "请先输入修改意见",
                    "Escribe primero una sugerencia de cambio",
                )
                .to_string();
            self.set_preview_status(message.clone(), true);
            cx.notify();
            return Err(anyhow::anyhow!(message));
        }
        let chosen = sources
            .iter()
            .zip(source_selected.iter())
            .filter(|(_, checked)| **checked)
            .map(|(source, _)| source.clone())
            .collect::<Vec<_>>();
        if chosen.is_empty() {
            let message = ui
                .text("请至少选择一条来源", "Selecciona al menos una fuente")
                .to_string();
            self.set_preview_status(message.clone(), true);
            cx.notify();
            return Err(anyhow::anyhow!(message));
        }
        if self.tasks.learning_skill.is_running() {
            let message = ui
                .text(
                    "后台提炼仍在进行，请稍候",
                    "La extracción en segundo plano sigue en curso",
                )
                .to_string();
            self.set_preview_status(message.clone(), true);
            cx.notify();
            return Err(anyhow::anyhow!(message));
        }
        let exemplars = self.learning_skills.exemplars();
        let cancel = process::cancel_token();
        let (tx, rx) = mpsc::channel::<std::result::Result<Skill, String>>();
        let lib = self.lib.clone();
        let job_root = root.clone();
        let job_cancel = cancel.clone();
        let spawned = std::thread::Builder::new()
            .name("clarora-skill-rewrite".into())
            .spawn(move || {
                let result = if lib.root != job_root {
                    Err("资料库已切换".to_string())
                } else if job_cancel.load(Ordering::SeqCst) {
                    Err("已取消".to_string())
                } else {
                    learning_skill_extract::rewrite_draft(
                        &lib,
                        &draft,
                        target_existing.as_ref(),
                        &chosen,
                        &feedback,
                        &exemplars,
                        &job_cancel,
                    )
                    .map_err(|error| format!("{error:#}"))
                };
                let result = if job_cancel.load(Ordering::SeqCst) && result.is_ok() {
                    Err("已取消".to_string())
                } else {
                    result
                };
                let _ = tx.send(result);
            });
        match spawned {
            Ok(_) => {
                self.learning_skill_generation.rewrite = Some(RewriteJob {
                    root,
                    draft_index,
                    cancel,
                    rx,
                });
                let message = ui
                    .text("正在按意见重写当前草稿…", "Reescribiendo el borrador…")
                    .to_string();
                self.set_preview_status(message, false);
            }
            Err(error) => {
                let message = match ui {
                    UiLang::Zh => format!("无法启动重写任务：{error}"),
                    UiLang::Es => format!("No se pudo iniciar la reescritura: {error}"),
                };
                self.set_preview_status(message.clone(), true);
                self.report_status(FeedbackKind::Error, message);
            }
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn poll_learning_skill_rewrite(&mut self, cx: &mut Context<Self>) -> bool {
        let received = {
            let Some(job) = self.learning_skill_generation.rewrite.as_ref() else {
                return false;
            };
            match job.rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => Err("重写任务意外中断".to_string()),
            }
        };
        let Some(job) = self.learning_skill_generation.rewrite.take() else {
            return false;
        };
        let canceled = job.cancel.load(Ordering::SeqCst);
        if canceled
            || self.lib.root != job.root
            || !matches!(self.learning_skill_generation.mode, Mode::Preview { .. })
        {
            cx.notify();
            return true;
        }
        let ui = self.ui_lang;
        match received {
            Ok(mut rewritten) => {
                if let Mode::Preview {
                    drafts,
                    saved,
                    status,
                    status_error,
                    ..
                } = &mut self.learning_skill_generation.mode
                    && let Some(slot) = drafts.get_mut(job.draft_index)
                {
                    if rewritten.id.trim().is_empty() {
                        rewritten.id = slot.id.clone();
                    }
                    *slot = rewritten;
                    if let Some(flag) = saved.get_mut(job.draft_index) {
                        *flag = false;
                    }
                    *status = ui
                        .text(
                            "已按意见重写当前草稿",
                            "Borrador actual reescrito según tu indicación",
                        )
                        .to_string();
                    *status_error = false;
                    self.report_status(
                        FeedbackKind::Info,
                        ui.text(
                            "已按意见重写当前草稿",
                            "Borrador actual reescrito según tu indicación",
                        )
                        .into(),
                    );
                }
            }
            Err(error) => {
                let canceled = error == "已取消";
                let message = if canceled {
                    ui.text("已取消重写", "Reescritura cancelada").to_string()
                } else {
                    match ui {
                        UiLang::Zh => format!("重写失败：{error}"),
                        UiLang::Es => format!("Error al reescribir: {error}"),
                    }
                };
                self.set_preview_status(message.clone(), !canceled);
                if !canceled {
                    self.report_status(FeedbackKind::Error, message);
                }
            }
        }
        cx.notify();
        true
    }

    pub(super) fn learning_skill_generation_regenerate(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let (root, origin, sources, source_selected, only_unextracted, active_kind) =
            match &self.learning_skill_generation.mode {
                Mode::Preview {
                    root,
                    origin,
                    sources,
                    source_selected,
                    only_unextracted,
                    active_kind,
                    ..
                } => (
                    root.clone(),
                    *origin,
                    sources.clone(),
                    source_selected.clone(),
                    *only_unextracted,
                    *active_kind,
                ),
                _ => return Ok(()),
            };
        let ui = self.ui_lang;
        if self.lib.root != root {
            let message = ui
                .text(
                    "资料库已切换，请重新提炼",
                    "La biblioteca cambió; vuelve a extraer.",
                )
                .to_string();
            self.set_preview_status(message.clone(), true);
            cx.notify();
            return Err(anyhow::anyhow!(message));
        }
        let chosen = sources
            .iter()
            .zip(source_selected.iter())
            .filter(|(_, checked)| **checked)
            .map(|(source, _)| source.clone())
            .collect::<Vec<_>>();
        if chosen.is_empty() {
            let message = ui
                .text("请至少选择一条来源", "Selecciona al menos una fuente")
                .to_string();
            self.set_preview_status(message.clone(), true);
            cx.notify();
            return Err(anyhow::anyhow!(message));
        }
        if self.tasks.learning_skill.is_running() {
            let message = ui
                .text(
                    "后台提炼仍在进行，请稍候",
                    "La extracción en segundo plano sigue en curso",
                )
                .to_string();
            self.set_preview_status(message.clone(), true);
            cx.notify();
            return Err(anyhow::anyhow!(message));
        }
        self.cancel_skill_rewrite();
        let request_id = self.learning_skill_generation.request_id();
        let label = ui.text("正在提炼学习 Skill…", "Extrayendo Skills de estudio…");
        let task_root = root.clone();
        let lib = self.lib.clone();
        let spawn_result =
            self.tasks
                .learning_skill
                .spawn(TaskScope::Application, move |cancel, _| {
                    let result = if lib.root != task_root {
                        Err("资料库已切换".to_string())
                    } else if cancel.load(Ordering::SeqCst) {
                        Err("已取消".to_string())
                    } else {
                        learning_skill_extract::extract(&lib, &chosen, &cancel)
                            .map_err(|error| format!("{error:#}"))
                    };
                    let result = if cancel.load(Ordering::SeqCst) {
                        Err("已取消".to_string())
                    } else {
                        result
                    };
                    Ok(Outcome::LearningSkillDrafts {
                        request_id,
                        root: task_root,
                        result,
                    })
                });
        if let Err(error) = spawn_result {
            let message = match ui {
                UiLang::Zh => format!("无法启动重新提炼：{error}"),
                UiLang::Es => format!("No se pudo reiniciar la extracción: {error}"),
            };
            self.set_preview_status(message.clone(), true);
            self.report_status(FeedbackKind::Error, message.clone());
            cx.notify();
            return Err(anyhow::anyhow!(message));
        }
        self.learning_skill_generation.mode = Mode::Extracting {
            request_id,
            root,
            origin,
            sources,
            selected: source_selected,
            only_unextracted,
            active_kind,
        };
        self.tasks.skill_notice = Some(TaskNotice::new(
            "提炼学习 Skill",
            "正在按当前规则重新生成 Skill 草稿，可继续学习其它内容；完成后点击「查看草稿」预览并保存。",
        ));
        self.report_status(FeedbackKind::Progress, label.into());
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_generation_confirm_sources(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let (origin, sources, selected, only_unextracted, active_kind) =
            match &self.learning_skill_generation.mode {
                Mode::Sources {
                    origin,
                    sources,
                    selected,
                    only_unextracted,
                    active_kind,
                    ..
                } => (
                    *origin,
                    sources.clone(),
                    selected.clone(),
                    *only_unextracted,
                    *active_kind,
                ),
                _ => return Ok(()),
            };
        self.start_learning_skill_extraction(
            origin,
            sources,
            selected,
            only_unextracted,
            active_kind,
            cx,
        )
    }

    pub(super) fn learning_skill_generation_select_draft(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        if self.cancel_skill_rewrite() {
            self.set_preview_status(
                self.ui_lang
                    .text("已取消重写", "Reescritura cancelada")
                    .to_string(),
                false,
            );
        }
        let exists = match &self.learning_skill_generation.mode {
            Mode::Preview { drafts, .. } => index < drafts.len(),
            _ => false,
        };
        if !exists {
            return;
        }
        if let Mode::Preview {
            selected,
            target_id,
            status,
            status_error,
            ..
        } = &mut self.learning_skill_generation.mode
        {
            *selected = index;
            *target_id = None;
            status.clear();
            *status_error = false;
            cx.notify();
        }
    }

    pub(super) fn learning_skill_generation_select_target(
        &mut self,
        target_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let ui = self.ui_lang;
        let target_exists = target_id.as_deref().is_none_or(|id| {
            self.learning_skills
                .book
                .skills()
                .iter()
                .any(|skill| skill.id == id)
        });
        if !target_exists {
            let message = ui
                .text(
                    "目标 Skill 不存在，请选择其他目标或新建",
                    "La Skill de destino no existe; elige otra o crea una nueva",
                )
                .to_string();
            self.set_preview_status(message.clone(), true);
            self.report_status(FeedbackKind::Error, message);
            cx.notify();
            return;
        }
        if let Mode::Preview {
            target_id: current,
            status,
            status_error,
            ..
        } = &mut self.learning_skill_generation.mode
        {
            *current = target_id;
            status.clear();
            *status_error = false;
            cx.notify();
        }
    }

    pub(super) fn learning_skill_generation_edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.cancel_skill_rewrite();
        let (draft, target_id, root) = match &self.learning_skill_generation.mode {
            Mode::Preview {
                drafts,
                selected,
                target_id,
                root,
                ..
            } => {
                let draft = drafts
                    .get(*selected)
                    .cloned()
                    .context("没有可编辑的 Skill 草稿")?;
                (draft, target_id.clone(), root.clone())
            }
            _ => return Ok(()),
        };
        let ui = self.ui_lang;
        if self.lib.root != root {
            let message = ui
                .text(
                    "资料库已切换，请重新提炼",
                    "La biblioteca cambió; vuelve a extraer.",
                )
                .to_string();
            self.set_preview_status(message.clone(), true);
            cx.notify();
            return Err(anyhow::anyhow!(message));
        }
        let (mut skill, editor_id) = if let Some(id) = target_id {
            let Some(target) = self
                .learning_skills
                .book
                .skills()
                .iter()
                .find(|skill| skill.id == id)
                .cloned()
            else {
                let message = ui
                    .text(
                        "目标 Skill 已删除，请选择其他目标或新建",
                        "La Skill de destino se eliminó; elige otra o crea una nueva.",
                    )
                    .to_string();
                self.set_preview_status(message.clone(), true);
                cx.notify();
                return Err(anyhow::anyhow!(message));
            };
            (learning_skill_extract::append(&target, &draft)?, id)
        } else {
            let mut skill = draft;
            skill.id.clear();
            (skill, String::new())
        };
        self.learning_skill_generation.mode = Mode::Closed;
        self.learning_skill_generation.visible = false;
        self.clear_skill_notice_if_idle();
        self.learning_skills.selected = (!editor_id.is_empty()).then(|| editor_id.clone());
        self.knowledge.selected = if editor_id.is_empty() {
            None
        } else {
            Some(knowledge_ui::Selection::Skill(editor_id.clone()))
        };
        if matches!(
            self.knowledge.filter,
            knowledge_ui::Filter::Annotation | knowledge_ui::Filter::Note
        ) {
            self.knowledge.filter = knowledge_ui::Filter::All;
        }
        self.learning_skills.draft_id = editor_id;
        self.learning_skills.editing = true;
        self.learning_skills.confirm_delete = false;
        self.learning_skills.notice.clear();
        self.learning_skills.draft_sources = Some(std::mem::take(&mut skill.sources));
        if self.page != "skills" {
            self.handle(Action::Page("skills".into()), window, cx);
        }
        self.load_learning_skill_fields(&skill, window, cx);
        let raw = self.value(InputKey::SkillPatterns, cx);
        self.learning_skill_draft_input_changed(&raw, cx);
        self.report_status(
            FeedbackKind::Info,
            ui.text("已载入草稿到编辑器", "Borrador cargado en el editor")
                .into(),
        );
        cx.notify();
        Ok(())
    }

    fn persist_learning_skill_draft(
        &mut self,
        draft: &Skill,
        target_id: Option<&str>,
        ui: UiLang,
    ) -> std::result::Result<(String, String), String> {
        if let Some(id) = target_id {
            let Some(target) = self
                .learning_skills
                .book
                .skills()
                .iter()
                .find(|skill| skill.id == id)
                .cloned()
            else {
                return Err(ui
                    .text(
                        "目标 Skill 已删除，请选择其他目标或新建",
                        "La Skill de destino se eliminó; elige otra o crea una nueva.",
                    )
                    .to_string());
            };
            let merged =
                learning_skill_extract::append(&target, draft).map_err(|e| e.to_string())?;
            let saved_id = target.id.clone();
            let target_title = if target.title.trim().is_empty() {
                ui.text("未命名", "Sin título").to_string()
            } else {
                target.title.clone()
            };
            match self.learning_skills.book.upsert(&self.lib.root, &merged) {
                Ok(saved) => {
                    self.learning_skills.set_book(saved);
                    Ok((
                        saved_id,
                        match ui {
                            UiLang::Zh => format!("已追加到「{target_title}」"),
                            UiLang::Es => format!("Añadido a «{target_title}»"),
                        },
                    ))
                }
                Err(error) => Err(match ui {
                    UiLang::Zh => format!("追加失败：{error:#}"),
                    UiLang::Es => format!("Error al añadir: {error:#}"),
                }),
            }
        } else {
            let mut skill = draft.clone();
            skill.id.clear();
            match self.learning_skills.book.upsert(&self.lib.root, &skill) {
                Ok(saved) => {
                    let id = saved
                        .skills()
                        .last()
                        .map(|skill| skill.id.clone())
                        .unwrap_or_default();
                    self.learning_skills.set_book(saved);
                    Ok((id, ui.text("已保存", "Guardado").to_string()))
                }
                Err(error) => Err(match ui {
                    UiLang::Zh => format!("保存失败：{error:#}"),
                    UiLang::Es => format!("Error al guardar: {error:#}"),
                }),
            }
        }
    }

    pub(super) fn learning_skill_generation_confirm(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.cancel_skill_rewrite();
        let (draft, target_id, root, selected_index) = match &self.learning_skill_generation.mode {
            Mode::Preview {
                drafts,
                selected,
                saved,
                target_id,
                root,
                ..
            } => {
                let Some(draft) = drafts.get(*selected).cloned() else {
                    return Ok(());
                };
                if saved.get(*selected).copied().unwrap_or(false) {
                    return Ok(());
                }
                (draft, target_id.clone(), root.clone(), *selected)
            }
            _ => return Ok(()),
        };
        let ui = self.ui_lang;
        if self.lib.root != root {
            let message = ui
                .text(
                    "资料库已切换，请重新提炼",
                    "La biblioteca cambió; vuelve a extraer.",
                )
                .to_string();
            self.set_preview_status(message.clone(), true);
            cx.notify();
            return Err(anyhow::anyhow!(message));
        }
        let (saved_id, notice) =
            match self.persist_learning_skill_draft(&draft, target_id.as_deref(), ui) {
                Ok(result) => result,
                Err(message) => {
                    self.set_preview_status(message.clone(), true);
                    cx.notify();
                    return Err(anyhow::anyhow!(message));
                }
            };
        let mut has_next = false;
        let mut close = false;
        let mut notice_message = notice.clone();
        if let Mode::Preview {
            selected,
            saved,
            target_id,
            status,
            status_error,
            ..
        } = &mut self.learning_skill_generation.mode
        {
            if let Some(slot) = saved.get_mut(selected_index) {
                *slot = true;
            }
            let remaining = saved.iter().filter(|saved| !**saved).count();
            if remaining == 0 {
                close = true;
            } else if let Some(next) = saved.iter().position(|saved| !*saved) {
                *selected = next;
                *target_id = None;
                has_next = true;
                notice_message = match ui {
                    UiLang::Zh => format!("已保存 1 条，还有 {remaining} 条未保存草稿"),
                    UiLang::Es => {
                        format!("Guardado 1; quedan {remaining} borradores sin guardar")
                    }
                };
                *status = notice_message.clone();
                *status_error = false;
            }
        }
        if has_next {
            self.report_status(FeedbackKind::Info, notice_message);
            cx.notify();
            return Ok(());
        }
        if close {
            self.learning_skill_generation.mode = Mode::Closed;
            self.learning_skill_generation.visible = false;
            self.clear_skill_notice_if_idle();
            self.learning_skills.draft_sources = None;
            self.learning_skill_select(&saved_id, window, cx);
            if let Some(saved_skill) = self
                .learning_skills
                .book
                .skills()
                .iter()
                .find(|skill| skill.id == saved_id)
                .cloned()
            {
                self.maybe_auto_compile_heuristic(&saved_skill, cx);
            }
            self.learning_skills.notice = notice;
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_generation_confirm_all(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.cancel_skill_rewrite();
        let (drafts, saved_flags, current_target, root, selected) =
            match &self.learning_skill_generation.mode {
                Mode::Preview {
                    drafts,
                    selected,
                    saved,
                    target_id,
                    root,
                    ..
                } => (
                    drafts.clone(),
                    saved.clone(),
                    target_id.clone(),
                    root.clone(),
                    *selected,
                ),
                _ => return Ok(()),
            };
        let ui = self.ui_lang;
        if self.lib.root != root {
            let message = ui
                .text(
                    "资料库已切换，请重新提炼",
                    "La biblioteca cambió; vuelve a extraer.",
                )
                .to_string();
            self.set_preview_status(message.clone(), true);
            cx.notify();
            return Err(anyhow::anyhow!(message));
        }
        let total_unsaved = saved_flags.iter().filter(|saved| !**saved).count();
        if total_unsaved == 0 {
            return Ok(());
        }
        let mut saved = saved_flags;
        let mut saved_count = 0usize;
        let mut last_saved_id: Option<String> = None;
        let mut failure: Option<(usize, Option<String>, String)> = None;
        for index in 0..drafts.len() {
            if saved[index] {
                continue;
            }
            let target = if index == selected {
                current_target.clone()
            } else {
                None
            };
            match self.persist_learning_skill_draft(&drafts[index], target.as_deref(), ui) {
                Ok((saved_id, _)) => {
                    saved[index] = true;
                    saved_count += 1;
                    last_saved_id = Some(saved_id);
                    if let Mode::Preview {
                        saved: mode_saved, ..
                    } = &mut self.learning_skill_generation.mode
                        && let Some(slot) = mode_saved.get_mut(index)
                    {
                        *slot = true;
                    }
                }
                Err(message) => {
                    failure = Some((index, target, message));
                    break;
                }
            }
        }
        if let Some((index, target, message)) = failure {
            let status = if saved_count == 0 {
                message
            } else {
                match ui {
                    UiLang::Zh => format!("已保存 {saved_count} 条，后续保存失败：{message}"),
                    UiLang::Es => {
                        format!("Se guardaron {saved_count}; error al guardar el resto: {message}")
                    }
                }
            };
            if let Mode::Preview {
                selected,
                target_id,
                status: preview_status,
                status_error,
                ..
            } = &mut self.learning_skill_generation.mode
            {
                *selected = index;
                *target_id = target;
                *preview_status = status.clone();
                *status_error = true;
            }
            self.report_status(FeedbackKind::Error, status.clone());
            cx.notify();
            return Err(anyhow::anyhow!(status));
        }
        self.learning_skill_generation.mode = Mode::Closed;
        self.learning_skill_generation.visible = false;
        self.clear_skill_notice_if_idle();
        self.learning_skills.draft_sources = None;
        let message = match ui {
            UiLang::Zh => format!("已保存 {saved_count} 条 Skill"),
            UiLang::Es => format!("Se guardaron {saved_count} Skills"),
        };
        if let Some(id) = last_saved_id {
            self.learning_skill_select(&id, window, cx);
        }
        self.learning_skills.notice = message.clone();
        self.report_status(FeedbackKind::Info, message);
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_generation_close(&mut self, cx: &mut Context<Self>) {
        self.cancel_skill_rewrite();
        match self.learning_skill_generation.mode {
            Mode::LoadingSources { .. } => {
                if self.tasks.foreground.is_running() {
                    self.tasks.foreground.cancel();
                    self.report_status(
                        FeedbackKind::Progress,
                        self.ui_lang.text("正在取消…", "Cancelando…").into(),
                    );
                }
                self.learning_skill_generation.mode = Mode::Closed;
                self.learning_skill_generation.visible = false;
            }
            Mode::Extracting { .. } => {
                // Closing the progress dialog only hides it: extraction keeps
                // running in the background so studying is never blocked.
                self.learning_skill_generation.visible = false;
            }
            _ => {
                self.learning_skill_generation.mode = Mode::Closed;
                self.learning_skill_generation.visible = false;
                self.clear_skill_notice_if_idle();
            }
        }
        cx.notify();
    }

    pub(super) fn finish_learning_skill_sources(
        &mut self,
        request_id: u64,
        root: PathBuf,
        cancelled: bool,
        result: Result<Vec<Source>, String>,
    ) {
        let matches = matches!(
            &self.learning_skill_generation.mode,
            Mode::LoadingSources {
                request_id: current,
                root: current_root,
            } if *current == request_id && *current_root == root
        );
        if !matches {
            return;
        }
        if self.lib.root != root {
            self.learning_skill_generation.mode = Mode::Closed;
            self.learning_skill_generation.visible = false;
            return;
        }
        let ui = self.ui_lang;
        let cancelled = cancelled || matches!(&result, Err(error) if error == "已取消");
        if cancelled {
            let message = ui
                .text("已取消读取资料。", "Lectura de materiales cancelada.")
                .to_string();
            self.learning_skill_generation.visible = true;
            self.learning_skill_generation.mode = Mode::Sources {
                origin: Origin::Library,
                sources: Vec::new(),
                selected: Vec::new(),
                only_unextracted: false,
                active_kind: None,
                status: message.clone(),
                status_error: false,
            };
            self.report_status(FeedbackKind::Info, message);
            return;
        }
        match result {
            Ok(sources) => {
                let empty = sources.is_empty();
                let selected = vec![false; sources.len()];
                let skills = self.learning_skills.book.skills();
                let mut only_unextracted = true;
                enforce_sources_filter(&sources, &mut only_unextracted, None, skills);
                let status = if empty {
                    ui.text(
                        "没有找到可提炼的资料。",
                        "No se encontraron materiales para extraer.",
                    )
                    .to_string()
                } else {
                    String::new()
                };
                self.learning_skill_generation.visible = true;
                self.learning_skill_generation.mode = Mode::Sources {
                    origin: Origin::Library,
                    sources,
                    selected,
                    only_unextracted,
                    active_kind: None,
                    status,
                    status_error: false,
                };
            }
            Err(error) => {
                let message = match ui {
                    UiLang::Zh => format!("读取资料失败：{error}"),
                    UiLang::Es => format!("Error al leer materiales: {error}"),
                };
                self.learning_skill_generation.visible = true;
                self.learning_skill_generation.mode = Mode::Sources {
                    origin: Origin::Library,
                    sources: Vec::new(),
                    selected: Vec::new(),
                    only_unextracted: false,
                    active_kind: None,
                    status: message.clone(),
                    status_error: true,
                };
                self.report_status(FeedbackKind::Error, message);
            }
        }
    }

    fn set_skill_notice_result(&mut self, state: TaskState, detail: String) {
        if let Some(notice) = self.tasks.skill_notice.as_mut() {
            notice.state = state;
            notice.detail = detail;
            notice.elapsed = notice.started.elapsed().as_secs();
        }
    }

    fn clear_skill_notice_if_idle(&mut self) {
        if !self.tasks.learning_skill.is_running() {
            self.tasks.skill_notice = None;
        }
    }

    pub(super) fn learning_skill_generation_cancel_background(&mut self, cx: &mut Context<Self>) {
        if self.tasks.learning_skill.is_running() {
            self.tasks.learning_skill.cancel();
            if let Some(notice) = self.tasks.skill_notice.as_mut() {
                notice.state = TaskState::Cancelling;
                notice.detail = "正在取消提炼…".into();
            }
            self.report_status(FeedbackKind::Progress, "正在取消提炼…".into());
            cx.notify();
        }
    }

    pub(super) fn learning_skill_generation_dismiss_background(&mut self, cx: &mut Context<Self>) {
        if self.tasks.learning_skill.is_running() {
            return;
        }
        self.tasks.skill_notice = None;
        if matches!(
            self.learning_skill_generation.mode,
            Mode::Preview { .. } | Mode::Sources { .. }
        ) {
            self.cancel_skill_rewrite();
            self.learning_skill_generation.mode = Mode::Closed;
            self.learning_skill_generation.visible = false;
        }
        cx.notify();
    }

    pub(super) fn learning_skill_generation_open_pending(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.learning_skill_generation.mode,
            Mode::Preview { .. } | Mode::Sources { .. } | Mode::Extracting { .. }
        ) {
            self.learning_skill_generation.visible = true;
            cx.notify();
        }
    }

    pub(super) fn poll_learning_skill_tasks(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut changed = false;
        if let Some(notice) = &mut self.tasks.skill_notice {
            if notice.state == TaskState::Running
                && self
                    .tasks
                    .learning_skill
                    .cancel_token()
                    .is_some_and(|token| token.load(Ordering::SeqCst))
            {
                notice.state = TaskState::Cancelling;
                notice.detail = "正在取消提炼…".into();
                changed = true;
            }
            changed |= notice.tick();
        }
        while let Some(event) = self.tasks.learning_skill.poll() {
            changed = true;
            match event {
                task_runtime::Event::Progress { .. } => {}
                task_runtime::Event::Completed(done) => {
                    let cancelled = done.cancelled;
                    let result = done.result;
                    let mut completion = domains::Completion {
                        cancelled,
                        chat: false,
                    };
                    match result {
                        Ok(outcome) => {
                            domains::complete(outcome, self, &mut completion, window, cx);
                        }
                        Err(error) => {
                            self.learning_skill_generation.mode = Mode::Closed;
                            self.learning_skill_generation.visible = false;
                            let message = match self.ui_lang {
                                UiLang::Zh => format!("提炼失败：{error}"),
                                UiLang::Es => format!("Error al extraer: {error}"),
                            };
                            self.set_skill_notice_result(TaskState::Failed, message.clone());
                            self.report_status(FeedbackKind::Error, message);
                        }
                    }
                    cx.notify();
                }
            }
        }
        changed |= self.poll_learning_skill_rewrite(cx);
        changed
    }

    pub(super) fn finish_learning_skill_drafts(
        &mut self,
        request_id: u64,
        root: PathBuf,
        cancelled: bool,
        result: Result<Vec<Skill>, String>,
    ) {
        let (origin, sources, selected, only_unextracted, active_kind) =
            match &self.learning_skill_generation.mode {
                Mode::Extracting {
                    request_id: current,
                    root: current_root,
                    origin,
                    sources,
                    selected,
                    only_unextracted,
                    active_kind,
                } if *current == request_id && *current_root == root => (
                    *origin,
                    sources.clone(),
                    selected.clone(),
                    *only_unextracted,
                    *active_kind,
                ),
                _ => return,
            };
        let was_visible = self.learning_skill_generation.visible;
        if self.lib.root != root {
            let message = match self.ui_lang {
                UiLang::Zh => "资料库已切换，无法继续提炼".to_string(),
                UiLang::Es => {
                    "La biblioteca cambió; no se puede continuar la extracción".to_string()
                }
            };
            self.learning_skill_generation.mode = Mode::Closed;
            self.learning_skill_generation.visible = false;
            self.set_skill_notice_result(TaskState::Failed, message.clone());
            self.report_status(FeedbackKind::Error, message);
            return;
        }
        let ui = self.ui_lang;
        let cancelled = cancelled || matches!(&result, Err(error) if error == "已取消");
        if cancelled {
            let message = ui
                .text(
                    "已取消提炼，已保留所选资料。",
                    "Extracción cancelada. Se mantiene la selección.",
                )
                .to_string();
            self.learning_skill_generation.visible = was_visible;
            self.learning_skill_generation.mode = Mode::Sources {
                origin,
                sources,
                selected,
                only_unextracted,
                active_kind,
                status: message.clone(),
                status_error: false,
            };
            self.set_skill_notice_result(TaskState::Cancelled, message.clone());
            self.report_status(FeedbackKind::Info, message);
            return;
        }
        match result {
            Ok(drafts) if drafts.is_empty() => {
                let message = ui
                    .text(
                        "没有找到可提炼的用法和例句，可以换材料重试。",
                        "No se encontraron usos y ejemplos que extraer. Prueba con otros materiales.",
                    )
                    .to_string();
                self.learning_skill_generation.visible = was_visible;
                self.learning_skill_generation.mode = Mode::Sources {
                    origin,
                    sources,
                    selected,
                    only_unextracted,
                    active_kind,
                    status: message.clone(),
                    status_error: false,
                };
                self.set_skill_notice_result(TaskState::Succeeded, message.clone());
                self.report_status(FeedbackKind::Info, message);
            }
            Ok(drafts) => {
                let count = drafts.len();
                let saved = vec![false; count];
                let target_id = None;
                self.learning_skill_generation.visible = true;
                self.learning_skill_generation.mode = Mode::Preview {
                    root,
                    drafts,
                    selected: 0,
                    saved,
                    target_id,
                    status: String::new(),
                    status_error: false,
                    origin,
                    sources,
                    source_selected: selected,
                    only_unextracted,
                    active_kind,
                };
                let detail = match ui {
                    UiLang::Zh => {
                        format!("已生成 {count} 条 Skill 草稿，已自动打开草稿预览，请确认并保存。")
                    }
                    UiLang::Es => format!(
                        "Se generaron {count} borradores de Skill y se abrió la vista previa para confirmarlos."
                    ),
                };
                self.set_skill_notice_result(TaskState::Succeeded, detail);
                self.report_status(
                    FeedbackKind::Info,
                    match ui {
                        UiLang::Zh => format!("Skill 草稿已生成（{count} 条）"),
                        UiLang::Es => format!("Borradores de Skill generados ({count})"),
                    },
                );
            }
            Err(error) => {
                let message = match ui {
                    UiLang::Zh => format!("提炼失败：{error}"),
                    UiLang::Es => format!("Error al extraer: {error}"),
                };
                self.learning_skill_generation.visible = was_visible;
                self.learning_skill_generation.mode = Mode::Sources {
                    origin,
                    sources,
                    selected,
                    only_unextracted,
                    active_kind,
                    status: message.clone(),
                    status_error: true,
                };
                self.set_skill_notice_result(TaskState::Failed, message.clone());
                self.report_status(FeedbackKind::Error, message);
            }
        }
    }

    fn learning_skill_generation_rules(
        &self,
        show_regenerate: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let open = self.learning_skill_generation.rules_open;
        let mut header = div().flex().items_center().gap_2().flex_wrap().child(
            self.button(
                "skill-gen-rules-toggle",
                if open {
                    ui.text("收起规则 ▴", "Ocultar ▴")
                } else {
                    ui.text("生成规则 ▾", "Reglas ▾")
                },
                Action::Skill(crate::domains::skills::Command::ToggleGenerationRules),
                cx,
            )
            .ghost(),
        );
        if show_regenerate {
            header = header.child(
                self.button(
                    "skill-gen-regenerate",
                    ui.text("按当前规则重新生成", "Regenerar con reglas actuales"),
                    Action::Skill(crate::domains::skills::Command::RegenerateDrafts),
                    cx,
                )
                .outline()
                .disabled(self.tasks.learning_skill.is_running()),
            );
        }
        let mut section = div().flex().flex_col().gap_2().child(header);
        if open {
            let exemplars = self.learning_skills.exemplars();
            let summary = if exemplars.is_empty() {
                ui.text("暂未设置风格范例", "Sin ejemplos de estilo")
                    .to_string()
            } else {
                let titles = exemplars
                    .iter()
                    .map(|skill| {
                        let title = skill.title.trim();
                        if title.is_empty() {
                            ui.text("未命名", "Sin título").to_string()
                        } else {
                            title.to_string()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(if ui == UiLang::Zh { "、" } else { ", " });
                match ui {
                    UiLang::Zh => format!("已附带 {} 条风格范例：{titles}", exemplars.len()),
                    UiLang::Es => {
                        format!("Incluye {} ejemplos de estilo: {titles}", exemplars.len())
                    }
                }
            };
            section = section
                .child(self.inputs.render(InputKey::SkillPromptConstraints))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            self.button(
                                "skill-gen-save-rules",
                                ui.text("保存规则", "Guardar reglas"),
                                Action::SaveSkillPromptConstraints,
                                cx,
                            )
                            .outline(),
                        )
                        .child(
                            self.button(
                                "skill-gen-reset-rules",
                                ui.text("恢复默认", "Restaurar"),
                                Action::ResetSkillPromptConstraints,
                                cx,
                            )
                            .ghost(),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(summary),
                );
        }
        section.into_any_element()
    }

    pub(super) fn learning_skill_generation_overlay(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let view = cx.entity().downgrade();
        let viewport = window.viewport_size();
        let panel_width = (f32::from(viewport.width) - 48.).clamp(320., 760.);
        let panel_max_height = (f32::from(viewport.height) - 80.).clamp(280., 720.);

        let mut body = div()
            .id("learning-skill-generation-body")
            .flex()
            .flex_col()
            .gap_3()
            .min_h_0()
            .flex_1()
            .overflow_y_scroll();
        let mut footer = div()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .flex_wrap();

        match &self.learning_skill_generation.mode {
            Mode::Closed => return div().into_any_element(),
            Mode::LoadingSources { .. } => {
                body = body
                    .child(
                        div()
                            .text_xl()
                            .font_semibold()
                            .child(ui.text("从资料提炼", "Extraer de materiales")),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text(
                                "正在后台读取收藏闪卡、批注和笔记…",
                                "Leyendo tarjetas favoritas, anotaciones y notas en segundo plano…",
                            )),
                    );
                let cancelling = self
                    .tasks
                    .foreground
                    .cancel_token()
                    .is_some_and(|token| token.load(Ordering::SeqCst));
                footer = footer.child(
                    self.button(
                        "skill-gen-cancel",
                        if cancelling {
                            ui.text("正在取消…", "Cancelando…")
                        } else {
                            ui.text("取消", "Cancelar")
                        },
                        Action::Cancel,
                        cx,
                    )
                    .disabled(!self.tasks.foreground.is_running()),
                );
            }
            Mode::Sources {
                origin,
                sources,
                selected,
                only_unextracted,
                active_kind,
                status,
                status_error,
            } => {
                body = body
                    .child(
                        div()
                            .text_xl()
                            .font_semibold()
                            .child(if *origin==Origin::Selection {ui.text("从划选文字提炼 Skill","Extraer Skill de la selección")} else if *origin == Origin::Chat {
                                ui.text("提炼这条问答为 Skill", "Extraer esta respuesta como Skill")
                            } else {
                                ui.text("选择要提炼的资料", "Selecciona materiales para extraer")
                            }),
                    )
                    .child(self.learning_skill_generation_rules(false, cx))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text(
                                "只发送下面勾选的文字；确认后才会调用模型。",
                                "Solo se enviarán los textos marcados; el modelo se llamará después de confirmar.",
                            )),
                    );
                let selected_count = selected.iter().filter(|checked| **checked).count();
                let selected_chars = sources
                    .iter()
                    .zip(selected.iter())
                    .filter(|(_, checked)| **checked)
                    .fold(0usize, |sum, (source, _)| {
                        sum.saturating_add(source.body.chars().count())
                    });
                let skills = self.learning_skills.book.skills();
                body = body.child(
                    div()
                        .text_xs()
                        .text_color(if selected_count > MAX_INPUT_SOURCES
                            || selected_chars > MAX_INPUT_CHARS
                        {
                            cx.theme().danger
                        } else {
                            cx.theme().muted_foreground
                        })
                        .child(match ui {
                            UiLang::Zh => format!(
                                "已选 {selected_count} / {MAX_INPUT_SOURCES} 条 · {selected_chars} / {MAX_INPUT_CHARS} 字符"
                            ),
                            UiLang::Es => format!(
                                "Seleccionadas {selected_count} / {MAX_INPUT_SOURCES} · {selected_chars} / {MAX_INPUT_CHARS} caracteres"
                            ),
                        }),
                );
                if sources.is_empty() {
                    let fresh_error = match &self.learning_skill_generation.mode {
                        Mode::Sources {
                            status,
                            status_error,
                            ..
                        } => (!status.is_empty()).then_some(*status_error),
                        _ => None,
                    };
                    if let Some(is_error) = fresh_error {
                        body = body.child(
                            div()
                                .text_sm()
                                .text_color(if is_error {
                                    cx.theme().danger
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .child(status.clone()),
                        );
                    }
                    if *origin == Origin::Library {
                        footer = footer.child(self.button(
                            "skill-gen-retry",
                            ui.text("重新读取", "Volver a leer"),
                            Action::Skill(crate::domains::skills::Command::StartMaterials),
                            cx,
                        ));
                    }
                } else {
                    let mut filter_row = div().flex().items_center().gap_2().flex_wrap().child(
                        self.button(
                            "skill-gen-kind-all",
                            ui.text("全部", "Todas"),
                            Action::Skill(crate::domains::skills::Command::SourceKindFilter(None)),
                            cx,
                        )
                        .outline()
                        .selected(active_kind.is_none()),
                    );
                    for kind in source_kinds(sources) {
                        filter_row = filter_row.child(
                            self.button(
                                format!("skill-gen-kind-{}", kind.tag()),
                                kind_label(ui, kind),
                                Action::Skill(crate::domains::skills::Command::SourceKindFilter(
                                    Some(kind.tag().to_string()),
                                )),
                                cx,
                            )
                            .outline()
                            .selected(*active_kind == Some(kind)),
                        );
                    }
                    if *origin == Origin::Library {
                        filter_row = filter_row.child(
                            self.button(
                                "skill-gen-unextracted",
                                if *only_unextracted {
                                    ui.text("只看未提炼 ✓", "Solo sin extraer ✓")
                                } else {
                                    ui.text("只看未提炼", "Solo sin extraer")
                                },
                                Action::Skill(
                                    crate::domains::skills::Command::SourceToggleUnextracted(
                                        !*only_unextracted,
                                    ),
                                ),
                                cx,
                            )
                            .outline()
                            .selected(*only_unextracted),
                        );
                    }
                    if selected_count > 0 {
                        filter_row = filter_row.child(
                            self.button(
                                "skill-gen-clear-selected",
                                ui.text("清空已选", "Quitar selección"),
                                Action::Skill(crate::domains::skills::Command::SourceClearSelected),
                                cx,
                            )
                            .ghost(),
                        );
                    }
                    body = body.child(filter_row);
                    let mut showed_kind = false;
                    for kind in source_kinds(sources) {
                        if active_kind.is_some_and(|active| active != kind) {
                            continue;
                        }
                        let indices = sources
                            .iter()
                            .enumerate()
                            .filter(|(_, source)| {
                                source.kind == kind
                                    && source_visible(
                                        source,
                                        *only_unextracted,
                                        *active_kind,
                                        skills,
                                    )
                            })
                            .map(|(index, _)| index)
                            .collect::<Vec<_>>();
                        if indices.is_empty() {
                            continue;
                        }
                        showed_kind = true;
                        let total = indices.len();
                        body = body.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .pt_2()
                                .child(div().text_sm().font_semibold().child(format!(
                                    "{} · {} / {}",
                                    kind_label(ui, kind),
                                    indices.iter().filter(|index| selected[**index]).count(),
                                    total
                                )))
                                .child(
                                    self.button(
                                        format!("skill-gen-category-{}", kind.tag()),
                                        match ui {
                                            UiLang::Zh => {
                                                format!("选满本类 (≤{MAX_INPUT_SOURCES} 条)")
                                            }
                                            UiLang::Es => {
                                                format!("Llenar categoría (≤{MAX_INPUT_SOURCES})")
                                            }
                                        },
                                        Action::Skill(
                                            crate::domains::skills::Command::SourceCategory(
                                                kind.tag().to_string(),
                                            ),
                                        ),
                                        cx,
                                    )
                                    .outline(),
                                ),
                        );
                        for index in indices {
                            let source = &sources[index];
                            let is_selected = selected[index];
                            let preview = if is_selected {
                                source.body.clone()
                            } else {
                                body_preview(&source.body)
                            };
                            let chars = source.body.chars().count();
                            let checkbox_view = view.clone();
                            let checkbox = Checkbox::new(("skill-gen-source", index))
                                .label(format!(
                                    "{} · {} {}",
                                    source.label,
                                    chars,
                                    ui.text("字符", "caracteres")
                                ))
                                .checked(is_selected)
                                .on_click(move |checked, _, cx| {
                                    let _ = checkbox_view.update(cx, |this, cx| {
                                        this.learning_skill_generation_toggle_source(
                                            index, *checked, cx,
                                        );
                                    });
                                });
                            body = body.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .p_3()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .child(checkbox)
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .when(!is_selected, |content| content.line_clamp(2))
                                            .child(preview),
                                    ),
                            );
                        }
                    }
                    if !showed_kind {
                        body = body.child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(ui.text(
                                    "当前筛选下没有资料。",
                                    "No hay materiales con este filtro.",
                                )),
                        );
                    }
                }
                if !sources.is_empty() {
                    let mut warning = None;
                    if selected_count == 0 {
                        warning = Some(
                            ui.text("请至少选择一条来源", "Selecciona al menos una fuente")
                                .to_string(),
                        );
                    } else if selected_count > MAX_INPUT_SOURCES {
                        warning = Some(match ui {
                            UiLang::Zh => format!("每次最多选择 {MAX_INPUT_SOURCES} 条来源"),
                            UiLang::Es => format!("Máximo {MAX_INPUT_SOURCES} fuentes por vez"),
                        });
                    } else if selected_chars > MAX_INPUT_CHARS {
                        warning = Some(match ui {
                            UiLang::Zh => {
                                format!("所选来源超过 {MAX_INPUT_CHARS} 字符，请减少来源或截取正文")
                            }
                            UiLang::Es => format!(
                                "Las fuentes superan {MAX_INPUT_CHARS} caracteres; reduce fuentes o recorta el texto"
                            ),
                        });
                    } else if sources
                        .iter()
                        .zip(selected.iter())
                        .any(|(source, checked)| *checked && source.body.trim().is_empty())
                    {
                        warning = Some(ui.text(
                            "所选来源没有可用正文，请选择有正文的来源",
                            "Las fuentes elegidas no tienen texto utilizable; elige fuentes con texto.",
                        ).to_string());
                    }
                    let has_warning = warning.is_some();
                    let text = warning.unwrap_or_else(|| status.clone());
                    let is_error = has_warning || *status_error;
                    if !text.is_empty() {
                        body = body.child(
                            div()
                                .text_sm()
                                .text_color(if is_error {
                                    cx.theme().danger
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .child(text),
                        );
                    }
                }
                let can_confirm = !sources.is_empty()
                    && selected_count > 0
                    && selected_count <= MAX_INPUT_SOURCES
                    && selected_chars <= MAX_INPUT_CHARS
                    && !self.tasks.learning_skill.is_running()
                    && sources
                        .iter()
                        .zip(selected.iter())
                        .all(|(source, checked)| !*checked || !source.body.trim().is_empty());
                footer = footer
                    .child(
                        self.button(
                            "skill-gen-close",
                            ui.text("关闭", "Cerrar"),
                            Action::Skill(crate::domains::skills::Command::CloseGeneration),
                            cx,
                        )
                        .outline(),
                    )
                    .child(
                        self.button(
                            "skill-gen-extract",
                            ui.text("提炼", "Extraer"),
                            Action::Skill(crate::domains::skills::Command::ConfirmSources),
                            cx,
                        )
                        .primary()
                        .disabled(!can_confirm),
                    );
            }
            Mode::Extracting { .. } => {
                body = body
                    .child(
                        div()
                            .text_xl()
                            .font_semibold()
                            .child(ui.text(
                                "正在后台提炼 Skill…",
                                "Extrayendo Skills en segundo plano…",
                            )),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text(
                                "生成期间可以继续学习其它内容；点击「后台运行」关闭此窗口不会中断任务，完成后可从顶部任务提示查看草稿。",
                                "Puedes seguir estudiando mientras se generan; «Segundo plano» cierra esta ventana sin detener la tarea y al terminar podrás abrir los borradores desde el aviso superior.",
                            )),
                    );
                let cancelling = self
                    .tasks
                    .learning_skill
                    .cancel_token()
                    .is_some_and(|token| token.load(Ordering::SeqCst));
                footer = footer
                    .child(
                        self.button(
                            "skill-gen-background",
                            ui.text("后台运行", "Segundo plano"),
                            Action::Skill(crate::domains::skills::Command::CloseGeneration),
                            cx,
                        )
                        .outline(),
                    )
                    .child(
                        self.button(
                            "skill-gen-cancel",
                            if cancelling {
                                ui.text("正在取消…", "Cancelando…")
                            } else {
                                ui.text("取消提炼", "Cancelar extracción")
                            },
                            Action::Skill(crate::domains::skills::Command::CancelBackground),
                            cx,
                        )
                        .disabled(!self.tasks.learning_skill.is_running() || cancelling),
                    );
            }
            Mode::Preview {
                drafts,
                selected,
                saved,
                target_id,
                status,
                status_error,
                ..
            } => {
                body = body
                    .child(
                        div().text_xl().font_semibold().child(
                            ui.text("预览 Skill 草稿", "Vista previa del borrador de Skill"),
                        ),
                    )
                    .child(self.learning_skill_generation_rules(true, cx));
                if drafts.len() > 1 {
                    let mut draft_row = div().flex().items_center().gap_2().flex_wrap();
                    for (index, draft) in drafts.iter().enumerate() {
                        let base_label = if draft.title.trim().is_empty() {
                            match ui {
                                UiLang::Zh => format!("草稿 {}", index + 1),
                                UiLang::Es => format!("Borrador {}", index + 1),
                            }
                        } else {
                            draft.title.clone()
                        };
                        let label = if saved.get(index).copied().unwrap_or(false) {
                            format!("✓ {base_label}")
                        } else {
                            base_label
                        };
                        let button = self
                            .button(
                                format!("skill-gen-draft-{index}"),
                                label,
                                Action::Skill(crate::domains::skills::Command::PreviewSelect(
                                    index,
                                )),
                                cx,
                            )
                            .outline();
                        draft_row = draft_row.child(if index == *selected {
                            button.primary()
                        } else {
                            button
                        });
                    }
                    body = body.child(draft_row);
                }
                let Some(draft) = drafts.get(*selected) else {
                    body = body.child(div().text_sm().child(ui.text(
                        "没有可用的 Skill 草稿",
                        "No hay un borrador de Skill disponible",
                    )));
                    footer = footer.child(
                        self.button(
                            "skill-gen-close",
                            ui.text("关闭", "Cerrar"),
                            Action::Skill(crate::domains::skills::Command::CloseGeneration),
                            cx,
                        )
                        .outline(),
                    );
                    return Self::learning_skill_panel(
                        window,
                        cx,
                        panel_width,
                        panel_max_height,
                        body,
                        footer,
                    );
                };
                let muted = cx.theme().muted_foreground;
                let field = |title: &str, value: String| {
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(muted)
                                .child(title.to_string()),
                        )
                        .child(if value.is_empty() {
                            div()
                                .text_sm()
                                .text_color(muted)
                                .child("—")
                                .into_any_element()
                        } else {
                            div()
                                .w_full()
                                .min_w_0()
                                .text_sm()
                                .child(value)
                                .into_any_element()
                        })
                };
                let list_text = |values: &[String]| {
                    if values.is_empty() {
                        "—".to_string()
                    } else {
                        values.join("\n")
                    }
                };
                body = body
                    .child(field(ui.text("标题", "Título"), draft.title.clone()))
                    .child(field(
                        ui.text("匹配模式", "Modo"),
                        crate::learning_skill_ui::match_mode_label(draft.match_mode, ui).into(),
                    ))
                    .child(field(
                        ui.text("预筛", "Prefiltro"),
                        crate::learning_skill_ui::prefilter_label(draft.prefilter, ui).into(),
                    ))
                    .child(field(
                        ui.text("反例", "Contraejemplos"),
                        list_text(&draft.anti_examples),
                    ))
                    .child(field(ui.text("用法", "Uso"), draft.summary.clone()))
                    .child(field(
                        ui.text("例句（0–5 条）", "Ejemplos (0–5)"),
                        list_text(&draft.examples),
                    ))
                    .child(field(
                        ui.text("匹配写法", "Formas de coincidencia"),
                        list_text(&draft.patterns),
                    ))
                    .child(field(ui.text("来源", "Fuentes"), list_text(&draft.sources)));
                let feedback = self.value(InputKey::SkillRewriteFeedback, cx);
                let rewriting = self.learning_skill_generation.rewrite_running();
                let mut rewrite_row = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.))
                            .child(self.inputs.render(InputKey::SkillRewriteFeedback)),
                    )
                    .child(
                        self.button(
                            "skill-gen-rewrite",
                            if rewriting {
                                ui.text("取消重写", "Cancelar reescritura")
                            } else {
                                ui.text("按意见重写", "Reescribir")
                            },
                            Action::Skill(crate::domains::skills::Command::RewriteDraft),
                            cx,
                        )
                        .outline(),
                    );
                if !feedback.trim().is_empty() {
                    rewrite_row = rewrite_row.child(
                        self.button(
                            "skill-gen-promote-feedback",
                            ui.text("+ 加入默认规则", "+ Añadir a reglas"),
                            Action::Skill(crate::domains::skills::Command::PromoteFeedbackToRule),
                            cx,
                        )
                        .ghost(),
                    );
                }
                body = body.child(rewrite_row);
                let target_options = std::iter::once((
                    ui.text("新建 Skill", "Crear nueva Skill").to_string(),
                    Action::Skill(crate::domains::skills::Command::PreviewTarget(String::new())),
                    target_id.is_none(),
                    false,
                ))
                .chain(
                    self.learning_skills
                        .book
                        .skills()
                        .iter()
                        .filter(|skill| learning_skill_extract::compatible_target(skill, draft))
                        .map(|skill| {
                            let id = skill.id.clone();
                            let label = if skill.title.trim().is_empty() {
                                ui.text("未命名", "Sin título").to_string()
                            } else {
                                skill.title.clone()
                            };
                            (
                                label,
                                Action::Skill(crate::domains::skills::Command::PreviewTarget(
                                    id.clone(),
                                )),
                                target_id.as_deref() == Some(id.as_str()),
                                false,
                            )
                        }),
                )
                .collect::<Vec<_>>();
                let selected_target = target_id.as_deref().and_then(|id| {
                    self.learning_skills
                        .book
                        .skills()
                        .iter()
                        .find(|skill| skill.id == id)
                        .cloned()
                });
                let similar_skill = if target_id.is_none() {
                    drafts
                        .get(*selected)
                        .and_then(|draft| {
                            learning_skill_extract::suggest_merge_target(
                                draft,
                                self.learning_skills.book.skills(),
                            )
                        })
                        .and_then(|id| {
                            self.learning_skills
                                .book
                                .skills()
                                .iter()
                                .find(|skill| skill.id == id)
                                .cloned()
                        })
                } else {
                    None
                };
                let target_label = match (&target_id, &selected_target) {
                    (Some(_), Some(skill)) => {
                        if skill.title.trim().is_empty() {
                            ui.text("未命名", "Sin título").to_string()
                        } else {
                            skill.title.clone()
                        }
                    }
                    (Some(_), None) => ui.text("目标已删除", "Destino eliminado").to_string(),
                    (None, _) => ui.text("新建 Skill", "Nueva Skill").to_string(),
                };
                let mut target_section = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .child(ui.text("保存到", "Guardar en")),
                    )
                    .child(
                        self.button_menu(
                            "skill-gen-target-menu",
                            target_label.clone(),
                            target_options,
                            cx,
                        )
                        .into_any_element(),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(if target_id.is_some() {
                                match ui {
                                    UiLang::Zh => format!(
                                        "将增量融合进「{target_label}」：保留原内容并去重补充新用法/例句/写法。"
                                    ),
                                    UiLang::Es => format!(
                                        "Se fusionará de forma incremental en «{target_label}»: conserva el contenido original y añade usos/ejemplos/formas sin duplicar."
                                    ),
                                }
                            } else {
                                ui.text(
                                    "默认保存为新 Skill；模型不会直接写入文件。",
                                    "Por defecto se guardará como una nueva Skill; el modelo no escribe directamente en el archivo.",
                                )
                                .to_string()
                            }),
                    );
                if let Some(target) = &selected_target {
                    let examples_full =
                        target.examples.len() >= learning_skill_extract::MAX_EXAMPLES;
                    let patterns_full =
                        target.patterns.len() >= learning_skill_extract::MAX_PATTERNS;
                    if examples_full || patterns_full {
                        let warning_text = match ui {
                            UiLang::Zh => format!(
                                "注意：「{target_label}」当前已有 {}/{} 条例句、{}/{} 条写法，已达上限的部分不会继续写入，建议改为「新建 Skill」。",
                                target.examples.len(),
                                learning_skill_extract::MAX_EXAMPLES,
                                target.patterns.len(),
                                learning_skill_extract::MAX_PATTERNS,
                            ),
                            UiLang::Es => format!(
                                "Aviso: «{target_label}» ya tiene {}/{} ejemplos y {}/{} patrones; las secciones llenas no añadirán más entradas. Se recomienda crear una nueva Skill.",
                                target.examples.len(),
                                learning_skill_extract::MAX_EXAMPLES,
                                target.patterns.len(),
                                learning_skill_extract::MAX_PATTERNS,
                            ),
                        };
                        target_section = target_section.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().warning)
                                .child(warning_text),
                        );
                    }
                } else if let Some(sim) = similar_skill {
                    let sim_title = if sim.title.trim().is_empty() {
                        ui.text("未命名", "Sin título").to_string()
                    } else {
                        sim.title.clone()
                    };
                    let sim_full = sim.examples.len() >= learning_skill_extract::MAX_EXAMPLES
                        || sim.patterns.len() >= learning_skill_extract::MAX_PATTERNS;
                    if sim_full {
                        target_section = target_section.child(div().text_xs().text_color(muted).child(
                            match ui {
                                UiLang::Zh => format!(
                                    "已有相似 Skill「{sim_title}」（例句 {}/{}、写法 {}/{}，已达上限），建议直接新建。",
                                    sim.examples.len(),
                                    learning_skill_extract::MAX_EXAMPLES,
                                    sim.patterns.len(),
                                    learning_skill_extract::MAX_PATTERNS,
                                ),
                                UiLang::Es => format!(
                                    "Existe una Skill similar «{sim_title}» ({}/{} ejemplos, {}/{} patrones; al límite). Se recomienda crear una nueva.",
                                    sim.examples.len(),
                                    learning_skill_extract::MAX_EXAMPLES,
                                    sim.patterns.len(),
                                    learning_skill_extract::MAX_PATTERNS,
                                ),
                            },
                        ));
                    } else {
                        target_section = target_section.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .flex_wrap()
                                .child(div().text_xs().text_color(muted).child(match ui {
                                    UiLang::Zh => {
                                        format!("已有相似 Skill「{sim_title}」，如需合并可切换：")
                                    }
                                    UiLang::Es => {
                                        format!("Existe una Skill similar «{sim_title}»:")
                                    }
                                }))
                                .child(
                                    self.button(
                                        "skill-gen-use-similar-target",
                                        ui.text("改为追加到此 Skill", "Añadir a esta Skill"),
                                        Action::Skill(
                                            crate::domains::skills::Command::PreviewTarget(
                                                sim.id.clone(),
                                            ),
                                        ),
                                        cx,
                                    )
                                    .ghost()
                                    .xsmall(),
                                ),
                        );
                    }
                }
                body = body.child(target_section);
                if !status.is_empty() {
                    body = body.child(
                        div()
                            .text_sm()
                            .text_color(if *status_error {
                                cx.theme().danger
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(status.clone()),
                    );
                }
                let unsaved_count = saved.iter().filter(|saved| !**saved).count();
                let current_saved = saved.get(*selected).copied().unwrap_or(false);
                let confirm = self
                    .button(
                        "skill-gen-confirm",
                        if current_saved {
                            ui.text("已保存 ✓", "Guardado ✓")
                        } else if target_id.is_some() {
                            ui.text("追加到 Skill", "Añadir a Skill")
                        } else {
                            ui.text("保存 Skill", "Guardar Skill")
                        },
                        Action::Skill(crate::domains::skills::Command::ConfirmGeneration),
                        cx,
                    )
                    .disabled(current_saved);
                footer = footer
                    .child(
                        self.button(
                            "skill-gen-close",
                            ui.text("取消", "Cancelar"),
                            Action::Skill(crate::domains::skills::Command::CloseGeneration),
                            cx,
                        )
                        .outline(),
                    )
                    .child(
                        self.button(
                            "skill-gen-edit",
                            ui.text("编辑", "Editar"),
                            Action::Skill(crate::domains::skills::Command::PreviewEdit),
                            cx,
                        )
                        .outline(),
                    );
                if unsaved_count >= 2 {
                    footer = footer.child(confirm.outline()).child(
                        self.button(
                            "skill-gen-confirm-all",
                            match ui {
                                UiLang::Zh => format!("全部保存 ({unsaved_count} 条)"),
                                UiLang::Es => format!("Guardar todo ({unsaved_count})"),
                            },
                            Action::Skill(crate::domains::skills::Command::ConfirmAllGeneration),
                            cx,
                        )
                        .primary(),
                    );
                } else {
                    footer = footer.child(confirm.primary());
                }
            }
        }

        Self::learning_skill_panel(window, cx, panel_width, panel_max_height, body, footer)
    }

    fn learning_skill_panel(
        window: &Window,
        cx: &Context<Self>,
        width: f32,
        max_height: f32,
        body: Stateful<Div>,
        footer: Div,
    ) -> AnyElement {
        let _ = window;
        div()
            .id("learning-skill-generation")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x050807cc))
            .child(
                div()
                    .id("learning-skill-generation-panel")
                    .w(px(width))
                    .max_h(px(max_height))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .rounded_2xl()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .text_color(cx.theme().foreground)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    )
                    .child(body)
                    .child(
                        div()
                            .flex_shrink_0()
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .pt_3()
                            .child(footer),
                    ),
            )
            .into_any_element()
    }
}
