//! Learning Skill library page and cached match hints.
use super::*;
use crate::audio_player_ui::card_menu_action_item;
use crate::domains::skills::Command;
use clarora_gpui::learning_skill_extract;
use clarora_gpui::learning_skill_grammar::{self as grammar, GrammarPreview, GrammarProgress};
use clarora_gpui::learning_skill_heuristic::{
    self as heuristic, HeuristicRuntime, SkillHeuristicSpec,
};
use clarora_gpui::learning_skill_occurrences::{
    self as occurrences, OccurrenceKind, OccurrenceTarget, ScanResult,
};
use clarora_gpui::learning_skills::{
    self, GrammarPrefilter, HeuristicStatus, MAX_ANTI_EXAMPLES, MatchMode, Skill, SkillBook,
};
use clarora_gpui::sentence_search::{Audition, Hit};
use gpui_component::StyledExt;

const OCCURRENCE_PREVIEW_LIMIT: usize = 5;
const DRAFT_PREVIEW_LIMIT: usize = 3;
const DRAFT_SCAN_DEBOUNCE: Duration = Duration::from_millis(250);

struct SkillWordTrigger {
    child: AnyElement,
    selected: bool,
}

impl gpui_component::Selectable for SkillWordTrigger {
    fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.selected
    }
}

impl IntoElement for SkillWordTrigger {
    type Element = AnyElement;

    fn into_element(self) -> Self::Element {
        self.child
    }
}

fn normalize_pattern_lines(value: &str) -> Vec<String> {
    value
        .lines()
        .map(|line| line.trim().trim_start_matches("- ").trim())
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

pub(super) fn match_mode_label(mode: MatchMode, ui: UiLang) -> &'static str {
    match mode {
        MatchMode::Lexical => ui.text("词汇/搭配", "Vocabulario"),
        MatchMode::Grammar => ui.text("语法结构 (AI)", "Gramática (IA)"),
    }
}

pub(super) fn prefilter_label(prefilter: GrammarPrefilter, ui: UiLang) -> &'static str {
    match prefilter {
        GrammarPrefilter::EnPresentParticiple => {
            ui.text("现在分词 (-ing)", "Participio presente (-ing)")
        }
        GrammarPrefilter::EnPastParticiple => ui.text("过去分词 (-ed)", "Participio pasado (-ed)"),
        GrammarPrefilter::EnClause => ui.text("从句/句型", "Cláusulas"),
        GrammarPrefilter::Any => ui.text("全部句子", "Todas las frases"),
    }
}

fn detail_occurrence_key(skill: &Skill) -> String {
    if skill.match_mode == MatchMode::Grammar {
        return format!(
            "{}:grammar:{}:{}",
            skill.id,
            skill.grammar_revision(),
            skill.heuristic_revision()
        );
    }
    format!("{}:{}", skill.id, skill.patterns.join("\u{1f}"))
}

fn draft_occurrence_key(patterns: &[String]) -> String {
    format!("draft:{}", patterns.join("\u{1f}"))
}

pub(super) fn selectable_plain_text(id: impl Into<SharedString>, text: &str) -> AnyElement {
    let escaped = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\n', "<br/>");
    TextView::html(id.into(), format!("<p>{escaped}</p>"))
        .selectable(true)
        .into_any_element()
}

enum GrammarEvent {
    Progress(GrammarProgress),
    Done(Result<GrammarPreview, String>, String),
}

struct GrammarJob {
    cancel: Cancel,
    rx: mpsc::Receiver<GrammarEvent>,
    verifying: bool,
}

impl Drop for GrammarJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

pub(super) struct HeuristicJob {
    pub(super) skill_id: String,
    pub(super) root: PathBuf,
    pub(super) cancel: Cancel,
    pub(super) manual: bool,
    pub(super) rx: mpsc::Receiver<std::result::Result<(Skill, bool), String>>,
}

impl Drop for HeuristicJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

#[derive(Default)]
pub(super) struct DetailOccurrences {
    pub(super) controller: occurrences::Controller,
    grammar_job: Option<GrammarJob>,
    grammar_preview: Option<GrammarPreview>,
    grammar_progress: Option<GrammarProgress>,
    pub(super) key: String,
    pub(super) scanning: bool,
    pub(super) result: Option<ScanResult>,
    pub(super) error: String,
    pub(super) kind_filter: Option<OccurrenceKind>,
    pub(super) expanded: bool,
    pub(super) audition: Option<Audition>,
    pub(super) audition_hits: Vec<Hit>,
    pub(super) audition_occurrence: Option<usize>,
}

#[derive(Default)]
pub(super) struct DraftOccurrences {
    pub(super) controller: occurrences::Controller,
    pub(super) active_key: String,
    /// (due time, key, patterns) while debouncing rapid editor changes.
    pub(super) pending: Option<(Instant, String, Vec<String>)>,
    pub(super) scanning: bool,
    pub(super) result: Option<ScanResult>,
    pub(super) error: String,
    pub(super) expanded: bool,
}

pub(super) struct OptimizationJob {
    pub(super) skill_id: String,
    pub(super) root: PathBuf,
    pub(super) cancel: Cancel,
    pub(super) rx: mpsc::Receiver<std::result::Result<(Skill, usize), String>>,
}

#[derive(Default)]
pub(super) struct OptimizationState {
    pub(super) job: Option<OptimizationJob>,
    pub(super) target_id: Option<String>,
    pub(super) result: Option<Skill>,
    pub(super) error: String,
    pub(super) using_custom_rules: bool,
    pub(super) exemplar_titles: Vec<String>,
    pub(super) sample_count: usize,
    pub(super) feedback_used: String,
}

impl OptimizationState {
    #[cfg(feature = "probes")]
    pub(super) fn is_running(&self) -> bool {
        self.job.is_some()
    }

    pub(super) fn is_running_for(&self, skill_id: &str) -> bool {
        self.job
            .as_ref()
            .is_some_and(|job| job.skill_id == skill_id)
    }

    pub(super) fn cancel(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel.store(true, Ordering::SeqCst);
        }
        self.discard_result();
    }

    pub(super) fn discard_result(&mut self) {
        self.target_id = None;
        self.result = None;
        self.error.clear();
        self.using_custom_rules = false;
        self.exemplar_titles.clear();
        self.sample_count = 0;
        self.feedback_used.clear();
    }
}

/// Cached library snapshot. File IO happens on page entry, reactivation and
/// explicit actions only; rendering reads this state.
pub(super) struct State {
    pub(super) book: SkillBook,
    match_cache: heuristic::HeuristicMatchCache,
    pub(super) heuristic_runtime: HeuristicRuntime,
    pub(super) heuristic_job: Option<HeuristicJob>,
    pub(super) heuristic_script_open: bool,
    /// Currently open clickable purple-underlined word popover ID.
    /// Controlled so drag-to-select can refuse opening and video playback
    /// can pause cleanly without losing the popover mid-read.
    pub(super) open_word_popover: Option<String>,
    pub(super) error: String,
    pub(super) selected: Option<String>,
    pub(super) editing: bool,
    pub(super) draft_id: String,
    pub(super) draft_sources: Option<Vec<String>>,
    pub(super) draft_mode: MatchMode,
    pub(super) draft_prefilter: GrammarPrefilter,
    pub(super) confirm_delete: bool,
    pub(super) notice: String,
    pub(super) exemplar_ids: Vec<String>,
    pub(super) heuristic_prompt_custom: bool,
    pub(super) constraints_custom: bool,
    pub(super) compiler_config: heuristic::HeuristicCompilerConfig,
    pub(super) agy_available: bool,
    pub(super) detail: DetailOccurrences,
    pub(super) draft: DraftOccurrences,
    pub(super) optimization: OptimizationState,
    pub(super) draft_subscription: Option<Subscription>,
}

impl State {
    pub(super) fn new(lib: &Library) -> Self {
        let mut state = Self {
            book: SkillBook::default(),
            match_cache: Default::default(),
            heuristic_runtime: HeuristicRuntime::spawn(),
            heuristic_job: None,
            heuristic_script_open: false,
            open_word_popover: None,
            error: String::new(),
            selected: None,
            editing: false,
            draft_id: String::new(),
            draft_sources: None,
            draft_mode: MatchMode::Lexical,
            draft_prefilter: GrammarPrefilter::Any,
            confirm_delete: false,
            notice: String::new(),
            exemplar_ids: Vec::new(),
            heuristic_prompt_custom: false,
            constraints_custom: false,
            compiler_config: heuristic::HeuristicCompilerConfig::default(),
            agy_available: false,
            detail: DetailOccurrences::default(),
            draft: DraftOccurrences::default(),
            optimization: OptimizationState::default(),
            draft_subscription: None,
        };
        state.reload(lib);
        state
    }

    pub(super) fn is_exemplar(&self, skill_id: &str) -> bool {
        self.exemplar_ids.iter().any(|id| id == skill_id)
    }

    pub(super) fn exemplars(&self) -> Vec<Skill> {
        self.exemplar_ids
            .iter()
            .filter_map(|id| {
                self.book
                    .skills()
                    .iter()
                    .find(|skill| &skill.id == id)
                    .cloned()
            })
            .collect()
    }

    pub(super) fn stop_audition(&mut self) {
        if let Some(queue) = self.detail.audition.as_mut() {
            queue.stop();
        }
        self.detail.audition_hits.clear();
        self.detail.audition_occurrence = None;
    }

    pub(super) fn clear_detail_scan(&mut self) {
        self.detail.controller.cancel();
        self.detail.grammar_job = None;
        self.detail.grammar_preview = None;
        self.detail.grammar_progress = None;
        self.detail.key.clear();
        self.detail.scanning = false;
        self.detail.result = None;
        self.detail.error.clear();
        self.detail.kind_filter = None;
        self.detail.expanded = false;
        self.stop_audition();
    }

    pub(super) fn clear_draft_scan(&mut self) {
        self.draft.controller.cancel();
        self.draft.active_key.clear();
        self.draft.pending = None;
        self.draft.scanning = false;
        self.draft.result = None;
        self.draft.error.clear();
        self.draft.expanded = false;
    }

    pub(super) fn audition_active(&self, index: usize) -> bool {
        self.detail.audition_occurrence == Some(index)
            && self
                .detail
                .audition
                .as_ref()
                .is_some_and(|queue| queue.index.is_some() && !queue.finished)
    }

    pub(super) fn detail_occurrence_kinds(&self) -> Vec<OccurrenceKind> {
        let Some(result) = &self.detail.result else {
            return Vec::new();
        };
        let mut kinds = Vec::new();
        for kind in [
            OccurrenceKind::Audio,
            OccurrenceKind::Video,
            OccurrenceKind::Card,
            OccurrenceKind::Annotation,
        ] {
            if result.occurrences.iter().any(|occ| occ.kind == kind) {
                kinds.push(kind);
            }
        }
        kinds
    }

    pub(super) fn detail_filtered_indices(&self) -> Vec<usize> {
        let Some(result) = &self.detail.result else {
            return Vec::new();
        };
        result
            .occurrences
            .iter()
            .enumerate()
            .filter(|(_, occ)| self.detail.kind_filter.is_none_or(|kind| occ.kind == kind))
            .map(|(index, _)| index)
            .collect()
    }

    pub(super) fn detail_visible_indices(&self) -> Vec<usize> {
        let mut indices = self.detail_filtered_indices();
        if !self.detail.expanded {
            indices.truncate(OCCURRENCE_PREVIEW_LIMIT);
        }
        indices
    }

    pub(super) fn detail_count_text(&self, ui: UiLang) -> String {
        if self.detail.scanning {
            return ui.text("扫描中…", "Buscando…").to_string();
        }
        if let Some(result) = &self.detail.result {
            if result.truncated || result.total_hits > result.occurrences.len() {
                return if ui == UiLang::Zh {
                    format!(
                        "前 {} 处 / 共 {} 处",
                        result.occurrences.len(),
                        result.total_hits
                    )
                } else {
                    format!(
                        "Primeras {} / total {}",
                        result.occurrences.len(),
                        result.total_hits
                    )
                };
            }
            return if ui == UiLang::Zh {
                format!("共 {} 处", result.total_hits)
            } else {
                format!("{} apariciones", result.total_hits)
            };
        }
        if !self.detail.error.is_empty() {
            return ui.text("扫描失败", "Error de escaneo").to_string();
        }
        String::new()
    }

    pub(super) fn draft_busy(&self) -> bool {
        self.draft.pending.is_some() || self.draft.scanning
    }

    pub(super) fn draft_status_text(&self, ui: UiLang) -> String {
        if self.draft_busy() {
            return ui.text("扫描中…", "Buscando…").to_string();
        }
        if !self.draft.error.is_empty() {
            return match ui {
                UiLang::Zh => format!("扫描失败：{}", self.draft.error),
                UiLang::Es => format!("Error de escaneo: {}", self.draft.error),
            };
        }
        if let Some(result) = &self.draft.result {
            if result.total_hits == 0 {
                return ui
                    .text(
                        "当前写法暂未在已有资料中命中",
                        "Sin coincidencias en tus materiales por ahora",
                    )
                    .to_string();
            }
            return match ui {
                UiLang::Zh => format!("当前写法可在已有资料中命中 {} 处", result.total_hits),
                UiLang::Es => format!(
                    "Coincide en {} lugares de tus materiales",
                    result.total_hits
                ),
            };
        }
        ui.text("扫描中…", "Buscando…").to_string()
    }

    pub(super) fn draft_sample_indices(&self) -> Vec<usize> {
        if !self.draft.expanded || self.draft_busy() {
            return Vec::new();
        }
        let Some(result) = &self.draft.result else {
            return Vec::new();
        };
        (0..result.occurrences.len().min(DRAFT_PREVIEW_LIMIT)).collect()
    }

    pub(super) fn set_book(&mut self, book: SkillBook) {
        let specs = book
            .skills()
            .iter()
            .filter_map(SkillHeuristicSpec::from_skill)
            .collect::<Vec<_>>();
        self.heuristic_runtime.sync_skills(specs);
        self.book = book;
        self.match_cache.clear();
        self.open_word_popover = None;
    }

    pub(super) fn cached_matches_arc(
        &self,
        text: &str,
    ) -> std::sync::Arc<[learning_skills::SkillMatch]> {
        self.match_cache
            .cached_matches_arc(&self.book, &self.heuristic_runtime, text)
    }

    pub(super) fn poll_heuristic_events(&mut self) -> bool {
        self.match_cache
            .poll_heuristic_events(&self.book, &self.heuristic_runtime)
    }

    pub(super) fn cached_matches(&self, text: &str) -> Vec<learning_skills::SkillMatch> {
        self.cached_matches_arc(text).to_vec()
    }

    fn reload(&mut self, lib: &Library) {
        self.exemplar_ids = learning_skill_extract::load_exemplar_ids(lib);
        self.heuristic_prompt_custom = heuristic::is_custom_system_prompt(lib);
        self.constraints_custom = learning_skill_extract::is_custom_constraints(lib);
        self.compiler_config = heuristic::load_compiler_config(lib);
        self.agy_available = heuristic::find_agy_binary().is_some();
        // Keep the snapshot the draft was opened against. A save attempts
        // against this baseline, so an external edit fails the version check
        // instead of being overwritten by the surviving draft.
        if self.editing {
            return;
        }
        match SkillBook::load(&lib.root) {
            Ok(book) => {
                self.set_book(book);
                self.error.clear();
                if self
                    .selected
                    .as_deref()
                    .is_some_and(|id| !self.book.skills().iter().any(|skill| skill.id == id))
                {
                    self.selected = None;
                    self.editing = false;
                }
                if !self.editing
                    && self.selected.is_none()
                    && let Some(first) = self.book.skills().first()
                {
                    self.selected = Some(first.id.clone());
                }
            }
            Err(error) => self.error = format!("{error:#}"),
        }
    }
}

#[derive(Clone)]
pub(super) struct PopoverAnnotation {
    pub(super) quote: String,
    pub(super) note: String,
    pub(super) edit_action: Action,
}

impl AppView {
    pub(super) fn reload_learning_skills(&mut self) {
        self.learning_skills.reload(&self.lib);
        self.knowledge.reload(&self.lib);
        let stale_skill_selection = matches!(
            &self.knowledge.selected,
            Some(knowledge_ui::Selection::Skill(id))
                if !self
                    .learning_skills
                    .book
                    .skills()
                    .iter()
                    .any(|skill| skill.id == *id)
        );
        if stale_skill_selection
            || (self.learning_skills.selected.is_none()
                && matches!(
                    self.knowledge.selected,
                    Some(knowledge_ui::Selection::Skill(_))
                ))
        {
            self.knowledge.selected = None;
        }
        if !self.learning_skills.editing && self.knowledge.selected.is_none() {
            let wants_skill = matches!(
                self.knowledge.filter,
                knowledge_ui::Filter::All | knowledge_ui::Filter::Skill
            );
            if wants_skill && let Some(id) = self.learning_skills.selected.clone() {
                self.knowledge.selected = Some(knowledge_ui::Selection::Skill(id));
            }
            if self.knowledge.selected.is_none() {
                match self.knowledge.filter {
                    knowledge_ui::Filter::All | knowledge_ui::Filter::Annotation => {
                        if let Some(entry) = self.knowledge.annotations.first() {
                            self.knowledge.selected =
                                Some(knowledge_ui::Selection::Annotation(entry.id.clone()));
                        } else if self.knowledge.filter == knowledge_ui::Filter::All
                            && let Some(entry) = self.knowledge.notes.first()
                        {
                            self.knowledge.selected =
                                Some(knowledge_ui::Selection::Note(entry.id.clone()));
                        }
                    }
                    knowledge_ui::Filter::Note => {
                        if let Some(entry) = self.knowledge.notes.first() {
                            self.knowledge.selected =
                                Some(knowledge_ui::Selection::Note(entry.id.clone()));
                        }
                    }
                    knowledge_ui::Filter::Skill => {}
                }
            }
        }
        if self.page == "skills" && !self.learning_skills.editing {
            self.sync_learning_skill_detail_scan();
        }
    }

    /// Start or refresh the read-only detail scan for the selected Skill.
    /// Recording anything other than a cache hit resets the preview view.
    pub(super) fn sync_learning_skill_detail_scan(&mut self) {
        if self.page != "skills" || self.learning_skills.editing {
            return;
        }
        let Some(skill) = self
            .learning_skills
            .selected
            .as_deref()
            .and_then(|id| {
                self.learning_skills
                    .book
                    .skills()
                    .iter()
                    .find(|skill| skill.id == id)
            })
            .cloned()
        else {
            self.learning_skills.clear_detail_scan();
            return;
        };
        let key = detail_occurrence_key(&skill);
        if self.learning_skills.detail.key == key
            && (self.learning_skills.detail.scanning
                || self.learning_skills.detail.result.is_some()
                || !self.learning_skills.detail.error.is_empty())
        {
            return;
        }
        self.learning_skills.clear_detail_scan();
        self.learning_skills.detail.kind_filter = None;
        self.learning_skills.detail.expanded = false;
        self.learning_skills.detail.error.clear();
        self.learning_skills.detail.result = None;
        self.learning_skills.detail.key = key.clone();
        if skill.match_mode == MatchMode::Grammar {
            if let Some(spec) = SkillHeuristicSpec::from_skill(&skill) {
                self.learning_skills.detail.scanning = true;
                self.learning_skills.detail.controller.request_heuristic(
                    &self.lib,
                    key,
                    spec,
                    self.learning_skills.heuristic_runtime.clone(),
                );
                return;
            }
            self.start_grammar_job(skill, false);
            return;
        }
        if skill.patterns.is_empty() {
            self.learning_skills.detail.controller.cancel();
            self.learning_skills.detail.key.clear();
            self.learning_skills.detail.scanning = false;
            return;
        }
        self.learning_skills.detail.scanning = true;
        let lib = self.lib.clone();
        self.learning_skills
            .detail
            .controller
            .request(&lib, key, skill.patterns.clone());
    }

    fn start_grammar_job(&mut self, skill: Skill, verifying: bool) {
        let lib = self.lib.clone();
        let cancel: Cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let (tx, rx) = mpsc::channel();
        let detail = &mut self.learning_skills.detail;
        detail.scanning = true;
        detail.error.clear();
        detail.grammar_progress = None;
        let spawned = std::thread::Builder::new()
            .name("skill-grammar".into())
            .spawn(move || {
                let result = if verifying {
                    grammar::scan_with_llm(&lib, &skill, &worker_cancel, |progress| {
                        let _ = tx.send(GrammarEvent::Progress(progress));
                    })
                } else {
                    grammar::preview(&lib, &skill, &worker_cancel)
                };
                // Completed batches survive errors and cancellation. Refresh them locally.
                let (preview, error) = match result {
                    Ok(preview) => (Ok(preview), String::new()),
                    Err(error) if verifying => {
                        let message = if worker_cancel.load(Ordering::SeqCst) {
                            String::new()
                        } else {
                            format!("{error:#}")
                        };
                        let refresh_cancel =
                            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                        (
                            grammar::preview(&lib, &skill, &refresh_cancel)
                                .map_err(|e| format!("{e:#}")),
                            message,
                        )
                    }
                    Err(error) => (Err(format!("{error:#}")), String::new()),
                };
                let _ = tx.send(GrammarEvent::Done(preview, error));
            });
        match spawned {
            Ok(_) => {
                detail.grammar_job = Some(GrammarJob {
                    cancel,
                    rx,
                    verifying,
                })
            }
            Err(error) => {
                detail.scanning = false;
                detail.error = error.to_string();
            }
        }
    }

    pub(super) fn learning_skill_verify_grammar(&mut self, cx: &mut Context<Self>) {
        if self.learning_skills.detail.grammar_job.is_some() || self.learning_skills.editing {
            return;
        }
        let Some(skill) = self
            .learning_skills
            .book
            .skills()
            .iter()
            .find(|skill| {
                Some(&skill.id) == self.learning_skills.selected.as_ref()
                    && skill.match_mode == MatchMode::Grammar
            })
            .cloned()
        else {
            return;
        };
        self.learning_skills.stop_audition();
        self.start_grammar_job(skill, true);
        cx.notify();
    }

    pub(super) fn learning_skill_cancel_grammar(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = &self.learning_skills.detail.grammar_job {
            job.cancel.store(true, Ordering::SeqCst);
        }
        cx.notify();
    }

    pub(super) fn maybe_auto_compile_heuristic(&mut self, skill: &Skill, cx: &mut Context<Self>) {
        if (skill.match_mode != MatchMode::Grammar && skill.anti_examples.is_empty())
            || skill.examples.is_empty()
            || skill.heuristic.status == HeuristicStatus::Disabled
            || (skill.heuristic.status != HeuristicStatus::None && !skill.heuristic_is_stale())
        {
            return;
        }
        self.learning_skill_start_heuristic_compile(skill.clone(), false, cx);
    }

    fn learning_skill_start_heuristic_compile(
        &mut self,
        skill: Skill,
        manual: bool,
        cx: &mut Context<Self>,
    ) {
        if self
            .learning_skills
            .heuristic_job
            .as_ref()
            .is_some_and(|job| job.skill_id == skill.id)
        {
            return;
        }
        if let Some(old) = self.learning_skills.heuristic_job.take() {
            old.cancel.store(true, Ordering::SeqCst);
        }
        let lib = self.lib.clone();
        let root = self.lib.root.clone();
        let job_root = root.clone();
        let cancel = process::cancel_token();
        let worker_cancel = cancel.clone();
        let job_skill = skill.clone();
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("clarora-skill-heuristic".into())
            .spawn(move || {
                let result = (|| -> std::result::Result<(Skill, bool), String> {
                    let matcher =
                        heuristic::compile_heuristic_matcher(&lib, &job_skill, &worker_cancel)
                            .map_err(|error| format!("{error:#}"))?;
                    if worker_cancel.load(Ordering::SeqCst) {
                        return Err("已取消".into());
                    }
                    let book = SkillBook::load(&job_root).map_err(|error| format!("{error:#}"))?;
                    let mut saved_skill = book
                        .skills()
                        .iter()
                        .find(|saved| saved.id == job_skill.id)
                        .cloned()
                        .ok_or_else(|| "Skill 已不存在，编译结果未保存".to_string())?;
                    if saved_skill.heuristic_source_hash() != job_skill.heuristic_source_hash() {
                        return Err("Skill 已改变，编译结果未保存".into());
                    }
                    let old_status = saved_skill.heuristic.status;
                    let old_script = saved_skill.heuristic.script.clone();
                    saved_skill.heuristic = matcher;
                    let preserved = matches!(
                        old_status,
                        HeuristicStatus::Ready | HeuristicStatus::Disabled
                    ) && saved_skill.heuristic.script == old_script
                        && saved_skill.heuristic.status == old_status;
                    let saved_book = book
                        .upsert(&job_root, &saved_skill)
                        .map_err(|error| format!("{error:#}"))?;
                    let saved = saved_book
                        .skills()
                        .iter()
                        .find(|saved| saved.id == job_skill.id)
                        .cloned()
                        .unwrap_or(saved_skill);
                    Ok((saved, preserved))
                })();
                let _ = tx.send(result);
            });
        match spawned {
            Ok(_) => {
                self.learning_skills.heuristic_job = Some(HeuristicJob {
                    skill_id: skill.id,
                    root,
                    cancel,
                    manual,
                    rx,
                });
                if manual {
                    self.learning_skills.notice = self
                        .ui_lang
                        .text("正在编译本地规则…", "Compilando regla local…")
                        .into();
                }
            }
            Err(error) => {
                if manual {
                    self.learning_skills.notice = match self.ui_lang {
                        UiLang::Zh => format!("无法启动本地规则编译：{error}"),
                        UiLang::Es => format!("No se pudo compilar la regla local: {error}"),
                    };
                }
            }
        }
        cx.notify();
    }

    pub(super) fn learning_skill_recompile_heuristic(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if self.learning_skills.editing {
            return Ok(());
        }
        let Some(skill) = self
            .learning_skills
            .selected
            .as_deref()
            .and_then(|id| {
                self.learning_skills
                    .book
                    .skills()
                    .iter()
                    .find(|skill| skill.id == id)
            })
            .cloned()
        else {
            return Ok(());
        };
        self.learning_skill_start_heuristic_compile(skill, true, cx);
        Ok(())
    }

    pub(super) fn learning_skill_toggle_heuristic_enabled(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(id) = self.learning_skills.selected.clone() else {
            return Ok(());
        };
        let Some(mut skill) = self
            .learning_skills
            .book
            .skills()
            .iter()
            .find(|skill| skill.id == id)
            .cloned()
        else {
            return Ok(());
        };
        skill.heuristic.status = match skill.heuristic.status {
            HeuristicStatus::Ready => HeuristicStatus::Disabled,
            HeuristicStatus::Disabled => HeuristicStatus::Ready,
            _ => return Ok(()),
        };
        let enabled = skill.heuristic.status == HeuristicStatus::Ready;
        let saved = self.learning_skills.book.upsert(&self.lib.root, &skill)?;
        self.learning_skills.set_book(saved);
        self.learning_skills.notice = if enabled {
            self.ui_lang.text("已启用本地规则", "Regla local activada")
        } else {
            self.ui_lang
                .text("已停用本地规则", "Regla local desactivada")
        }
        .into();
        self.learning_skills.clear_detail_scan();
        self.sync_learning_skill_detail_scan();
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_toggle_heuristic_script(&mut self, cx: &mut Context<Self>) {
        self.learning_skills.heuristic_script_open = !self.learning_skills.heuristic_script_open;
        cx.notify();
    }

    pub(super) fn learning_skill_mark_anti_example(
        &mut self,
        skill_id: &str,
        sentence: &str,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let sentence = sentence.trim();
        if sentence.is_empty() || sentence.chars().count() > 180 {
            return Ok(());
        }
        let Some(mut skill) = self
            .learning_skills
            .book
            .skills()
            .iter()
            .find(|skill| skill.id == skill_id)
            .cloned()
        else {
            return Ok(());
        };
        if skill
            .anti_examples
            .iter()
            .any(|anti| anti.trim() == sentence)
        {
            return Ok(());
        }
        if skill.anti_examples.len() >= MAX_ANTI_EXAMPLES {
            let notice = self
                .ui_lang
                .text("反例最多 10 条", "Máximo 10 contraejemplos")
                .to_string();
            self.learning_skills.notice = notice.clone();
            self.report_status(FeedbackKind::Info, notice);
            cx.notify();
            return Ok(());
        }
        skill.anti_examples.push(sentence.to_string());
        let saved = self.learning_skills.book.upsert(&self.lib.root, &skill)?;
        self.learning_skills.set_book(saved);
        let notice = self
            .ui_lang
            .text(
                "已标记为反例，正在优化本地规则",
                "Marcado como contraejemplo; optimizando la regla local",
            )
            .to_string();
        self.learning_skills.notice = notice.clone();
        self.report_status(FeedbackKind::Info, notice);
        if let Some(saved) = self
            .learning_skills
            .book
            .skills()
            .iter()
            .find(|saved| saved.id == skill_id)
            .cloned()
        {
            self.maybe_auto_compile_heuristic(&saved, cx);
        }
        cx.notify();
        Ok(())
    }

    fn poll_learning_skill_heuristic_job(&mut self) -> bool {
        let received = {
            let Some(job) = self.learning_skills.heuristic_job.as_ref() else {
                return false;
            };
            match job.rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err("本地规则编译任务意外中断".to_string())
                }
            }
        };
        let Some(job) = self.learning_skills.heuristic_job.take() else {
            return false;
        };
        if job.cancel.load(Ordering::SeqCst) || self.lib.root != job.root {
            return true;
        }
        match received {
            Ok((saved, preserved)) if saved.id == job.skill_id => {
                if let Ok(book) = SkillBook::load(&self.lib.root) {
                    self.learning_skills.set_book(book);
                    if self.learning_skills.selected.as_deref() == Some(job.skill_id.as_str()) {
                        self.learning_skills.clear_detail_scan();
                        self.sync_learning_skill_detail_scan();
                    }
                    if job.manual {
                        self.learning_skills.notice = if preserved {
                            self.ui_lang
                                .text("已保留原有可用规则", "Se mantuvo la regla anterior")
                        } else if saved.heuristic.status == HeuristicStatus::Ready {
                            self.ui_lang.text("本地规则已就绪", "Regla local lista")
                        } else if saved.heuristic.status == HeuristicStatus::LlmFallback {
                            self.ui_lang.text(
                                "本地规则未达标，已切换 AI 复核模式",
                                "Regla local no aprobada; usando verificación con IA",
                            )
                        } else {
                            self.ui_lang
                                .text("本地规则已更新", "Regla local actualizada")
                        }
                        .into();
                    }
                }
            }
            Ok(_) => {
                if job.manual {
                    self.learning_skills.notice = self
                        .ui_lang
                        .text(
                            "编译结果与当前 Skill 不匹配，已丢弃",
                            "Resultado descartado",
                        )
                        .into();
                }
            }
            Err(error) => {
                if job.manual && error != "已取消" {
                    self.learning_skills.notice = match self.ui_lang {
                        UiLang::Zh => format!("编译失败：{error}"),
                        UiLang::Es => format!("Error de compilación: {error}"),
                    };
                }
            }
        }
        true
    }

    pub(super) fn learning_skill_set_match_mode(
        &mut self,
        mode: MatchMode,
        cx: &mut Context<Self>,
    ) {
        self.learning_skills.draft_mode = mode;
        let raw = self.value(InputKey::SkillPatterns, cx);
        self.learning_skill_draft_input_changed(&raw, cx);
        cx.notify();
    }

    /// Called when entering the knowledge page: editor drafts resume their
    /// debounced scan, while the detail view refreshes the selected Skill.
    pub(super) fn learning_skill_page_entered(&mut self, cx: &mut Context<Self>) {
        if self.page != "skills" {
            return;
        }
        if self.learning_skills.editing {
            let raw = self.value(InputKey::SkillPatterns, cx);
            self.learning_skill_draft_input_changed(&raw, cx);
        } else {
            self.sync_learning_skill_detail_scan();
        }
    }

    /// Stop live audition and cancel unfinished scans when leaving the page.
    /// The selected Skill ID stays so returning restores the same detail.
    pub(super) fn learning_skill_leave_page(&mut self) {
        self.learning_skills.optimization.cancel();
        self.learning_skills.clear_detail_scan();
        self.learning_skills.clear_draft_scan();
    }

    pub(super) fn learning_skill_clear_occurrences(&mut self) {
        self.learning_skills.clear_detail_scan();
        self.learning_skills.clear_draft_scan();
    }

    pub(super) fn learning_skill_draft_input_changed(&mut self, raw: &str, cx: &mut Context<Self>) {
        if !self.learning_skills.editing {
            return;
        }
        let patterns = normalize_pattern_lines(raw);
        let draft = &mut self.learning_skills.draft;
        draft.controller.cancel();
        draft.active_key.clear();
        draft.scanning = false;
        draft.result = None;
        draft.error.clear();
        draft.expanded = false;
        if patterns.is_empty() || self.learning_skills.draft_mode == MatchMode::Grammar {
            draft.pending = None;
        } else {
            let key = draft_occurrence_key(&patterns);
            draft.pending = Some((Instant::now() + DRAFT_SCAN_DEBOUNCE, key, patterns));
        }
        cx.notify();
    }

    pub(super) fn poll_learning_skill_occurrences(&mut self, _cx: &mut Context<Self>) -> bool {
        let mut changed = self.poll_learning_skill_heuristic_job();
        changed |= self.learning_skills.poll_heuristic_events();
        let detail = &mut self.learning_skills.detail;
        if let Some(job) = &detail.grammar_job {
            let mut done = None;
            loop {
                match job.rx.try_recv() {
                    Ok(GrammarEvent::Progress(progress)) => {
                        detail.grammar_progress = Some(progress);
                        changed = true;
                    }
                    Ok(GrammarEvent::Done(result, error)) => {
                        done = Some((result, error));
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        done = Some((Err("Grammar worker disconnected".into()), String::new()));
                        break;
                    }
                }
            }
            if let Some((result, error)) = done {
                detail.grammar_job = None;
                detail.grammar_progress = None;
                detail.scanning = false;
                detail.error = error;
                match result {
                    Ok(preview) => {
                        detail.result = Some(preview.scan.clone());
                        detail.grammar_preview = Some(preview);
                        detail.kind_filter = None;
                    }
                    Err(error) => detail.error = error,
                }
                changed = true;
            }
        }
        if let Some(response) = self.learning_skills.detail.controller.poll()
            && response.key == self.learning_skills.detail.key
        {
            self.learning_skills.detail.scanning = false;
            match response.result {
                Ok(result) => {
                    if let Some(filter) = self.learning_skills.detail.kind_filter
                        && !result.occurrences.iter().any(|occ| occ.kind == filter)
                    {
                        self.learning_skills.detail.kind_filter = None;
                    }
                    self.learning_skills.detail.result = Some(result);
                    self.learning_skills.detail.error.clear();
                }
                Err(error) => {
                    self.learning_skills.detail.error = error;
                    self.learning_skills.detail.result = None;
                }
            }
            changed = true;
        }
        if self.page == "skills" && self.learning_skills.editing {
            let due = self
                .learning_skills
                .draft
                .pending
                .as_ref()
                .is_some_and(|(at, _, _)| *at <= Instant::now());
            if due && let Some((_, key, patterns)) = self.learning_skills.draft.pending.take() {
                let lib = self.lib.clone();
                let draft = &mut self.learning_skills.draft;
                draft.active_key = key.clone();
                draft.scanning = true;
                draft.result = None;
                draft.error.clear();
                draft.expanded = false;
                draft.controller.request(&lib, key, patterns);
                changed = true;
            }
            if let Some(response) = self.learning_skills.draft.controller.poll()
                && response.key == self.learning_skills.draft.active_key
            {
                self.learning_skills.draft.scanning = false;
                match response.result {
                    Ok(result) => {
                        self.learning_skills.draft.result = Some(result);
                        self.learning_skills.draft.error.clear();
                    }
                    Err(error) => {
                        self.learning_skills.draft.error = error;
                        self.learning_skills.draft.result = None;
                    }
                }
                changed = true;
            }
        }
        if self.page == "skills" && self.learning_skills.detail.audition_occurrence.is_some() {
            let mut failure = None;
            let mut finished = false;
            if let Some(queue) = self.learning_skills.detail.audition.as_mut()
                && !self.learning_skills.detail.audition_hits.is_empty()
            {
                match queue.poll(&self.learning_skills.detail.audition_hits) {
                    Ok(updated) => {
                        changed |= updated;
                        finished = queue.finished;
                    }
                    Err(error) => failure = Some(format!("{error:#}")),
                }
            }
            if let Some(error) = failure {
                self.learning_skills.stop_audition();
                self.report_status(FeedbackKind::Error, format!("试听失败：{error}"));
                changed = true;
            } else if finished {
                self.learning_skills.stop_audition();
                changed = true;
            }
        }
        changed
    }

    pub(super) fn learning_skill_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.knowledge.show_list = false;
        self.knowledge.detail_scroll.set_offset(Point::default());
        self.learning_skills.selected = None;
        self.knowledge.selected = None;
        self.learning_skills.optimization.cancel();
        self.learning_skills.clear_detail_scan();
        self.learning_skills.clear_draft_scan();
        self.learning_skills.draft_id.clear();
        self.learning_skills.draft_sources = None;
        self.learning_skills.editing = true;
        self.learning_skills.confirm_delete = false;
        self.learning_skills.notice.clear();
        self.set(InputKey::SkillTitle, "", window, cx);
        self.set(InputKey::SkillBody, "", window, cx);
        self.set(InputKey::SkillExamples, "", window, cx);
        self.learning_skills.draft_mode = MatchMode::Lexical;
        self.learning_skills.draft_prefilter = GrammarPrefilter::Any;
        self.set(InputKey::SkillAntiExamples, "", window, cx);
        self.set(InputKey::SkillPatterns, "", window, cx);
        self.learning_skill_draft_input_changed("", cx);
        cx.notify();
    }

    pub(super) fn learning_skill_new_prefilled(
        &mut self,
        prefill: crate::writing_ui::SkillPrefill,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.learning_skill_new(window, cx);
        let examples = prefill.examples.join("\n");
        let patterns = prefill.patterns.join("\n");
        if !prefill.source.trim().is_empty() {
            self.learning_skills.draft_sources = Some(vec![prefill.source]);
        }
        self.set(InputKey::SkillTitle, prefill.title, window, cx);
        self.set(InputKey::SkillBody, prefill.summary, window, cx);
        self.set(InputKey::SkillExamples, examples, window, cx);
        self.set(InputKey::SkillPatterns, patterns.clone(), window, cx);
        self.learning_skill_draft_input_changed(&patterns, cx);
        cx.notify();
    }

    pub(super) fn learning_skill_select(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.knowledge.show_list = false;
        self.knowledge.detail_scroll.set_offset(Point::default());
        self.learning_skills.selected = Some(id.to_string());
        self.learning_skills.editing = false;
        self.learning_skills.draft_sources = None;
        self.learning_skills.confirm_delete = false;
        self.learning_skills.notice.clear();
        self.learning_skills.heuristic_script_open = false;
        self.learning_skills.optimization.cancel();
        self.learning_skills.clear_detail_scan();
        self.learning_skills.clear_draft_scan();
        if matches!(
            self.knowledge.filter,
            knowledge_ui::Filter::Annotation | knowledge_ui::Filter::Note
        ) {
            self.knowledge.filter = knowledge_ui::Filter::Skill;
        }
        self.knowledge.selected = Some(knowledge_ui::Selection::Skill(id.to_string()));
        if let Some(skill) = self
            .learning_skills
            .book
            .skills()
            .iter()
            .find(|skill| skill.id == id)
            .cloned()
        {
            self.load_learning_skill_fields(&skill, window, cx);
        }
        self.sync_learning_skill_detail_scan();
        cx.notify();
    }

    pub(super) fn learning_skill_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.learning_skills.selected.clone() else {
            return;
        };
        let Some(skill) = self
            .learning_skills
            .book
            .skills()
            .iter()
            .find(|skill| skill.id == id)
            .cloned()
        else {
            return;
        };
        self.learning_skills.draft_id = skill.id.clone();
        self.learning_skills.draft_sources = None;
        self.learning_skills.editing = true;
        self.learning_skills.confirm_delete = false;
        self.learning_skills.notice.clear();
        self.learning_skills.optimization.cancel();
        self.learning_skills.clear_detail_scan();
        self.learning_skills.clear_draft_scan();
        self.knowledge.selected = Some(knowledge_ui::Selection::Skill(
            self.learning_skills.selected.clone().unwrap(),
        ));
        self.load_learning_skill_fields(&skill, window, cx);
        let raw = self.value(InputKey::SkillPatterns, cx);
        self.learning_skill_draft_input_changed(&raw, cx);
        cx.notify();
    }

    pub(super) fn learning_skill_cancel_edit(&mut self, cx: &mut Context<Self>) {
        self.learning_skills.editing = false;
        self.learning_skills.draft_id.clear();
        self.learning_skills.draft_sources = None;
        self.learning_skills.confirm_delete = false;
        self.learning_skills.clear_draft_scan();
        self.learning_skills.clear_detail_scan();
        // The draft is being discarded, so it is safe to pick up an external
        // file change that was intentionally held back while editing.
        self.reload_learning_skills();
        cx.notify();
    }

    pub(super) fn load_learning_skill_fields(
        &mut self,
        skill: &Skill,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.learning_skills.draft_mode = skill.match_mode;
        self.learning_skills.draft_prefilter = skill.prefilter;
        self.set(
            InputKey::SkillAntiExamples,
            skill.anti_examples.join("\n"),
            window,
            cx,
        );
        self.set(InputKey::SkillTitle, skill.title.clone(), window, cx);
        self.set(InputKey::SkillBody, skill.summary.clone(), window, cx);
        self.set(
            InputKey::SkillExamples,
            skill.examples.join("\n"),
            window,
            cx,
        );
        self.set(
            InputKey::SkillPatterns,
            skill.patterns.join("\n"),
            window,
            cx,
        );
    }

    fn draft_skill(&self, cx: &Context<Self>) -> Skill {
        let existing = self
            .learning_skills
            .book
            .skills()
            .iter()
            .find(|skill| skill.id == self.learning_skills.draft_id);
        let heuristic = existing
            .filter(|skill| skill.match_mode == self.learning_skills.draft_mode)
            .map(|skill| skill.heuristic.clone())
            .unwrap_or_default();
        Skill {
            id: self.learning_skills.draft_id.clone(),
            title: self.value(InputKey::SkillTitle, cx).trim().to_string(),
            summary: self.value(InputKey::SkillBody, cx).trim().to_string(),
            examples: normalize_pattern_lines(&self.value(InputKey::SkillExamples, cx)),
            patterns: normalize_pattern_lines(&self.value(InputKey::SkillPatterns, cx)),
            sources: Vec::new(),
            enabled: true,
            match_mode: self.learning_skills.draft_mode,
            prefilter: self.learning_skills.draft_prefilter,
            anti_examples: normalize_pattern_lines(&self.value(InputKey::SkillAntiExamples, cx)),
            heuristic,
        }
    }

    pub(super) fn learning_skill_save(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let is_new = self.learning_skills.draft_id.is_empty();
        let mut skill = self.draft_skill(cx);
        if !is_new
            && let Some(existing) = self
                .learning_skills
                .book
                .skills()
                .iter()
                .find(|existing| existing.id == skill.id)
        {
            skill.sources = existing.sources.clone();
            skill.enabled = existing.enabled;
        }
        if let Some(sources) = self.learning_skills.draft_sources.clone() {
            skill.sources = sources;
        }
        let saved = self.learning_skills.book.upsert(&self.lib.root, &skill)?;
        let selected = if is_new {
            saved.skills().last().map(|skill| skill.id.clone())
        } else {
            Some(skill.id.clone())
        };
        self.learning_skills.set_book(saved);
        self.learning_skills.selected = selected.clone();
        self.learning_skills.draft_id.clear();
        self.learning_skills.draft_sources = None;
        self.learning_skills.editing = false;
        self.learning_skills.confirm_delete = false;
        self.learning_skills.notice = self.ui_lang.text("已保存", "Guardado").into();
        self.learning_skills.clear_detail_scan();
        self.learning_skills.clear_draft_scan();
        if matches!(
            self.knowledge.filter,
            knowledge_ui::Filter::Annotation | knowledge_ui::Filter::Note
        ) {
            self.knowledge.filter = knowledge_ui::Filter::Skill;
        }
        self.knowledge.selected = selected.map(knowledge_ui::Selection::Skill);
        if let Some(id) = self.learning_skills.selected.clone()
            && let Some(saved) = self
                .learning_skills
                .book
                .skills()
                .iter()
                .find(|skill| skill.id == id)
                .cloned()
        {
            self.load_learning_skill_fields(&saved, window, cx);
            self.maybe_auto_compile_heuristic(&saved, cx);
        }
        self.sync_learning_skill_detail_scan();
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_toggle_enabled(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let Some(id) = self.learning_skills.selected.clone() else {
            return Ok(());
        };
        self.learning_skill_toggle_enabled_by_id(&id, cx)
    }

    pub(super) fn learning_skill_toggle_enabled_by_id(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(mut skill) = self
            .learning_skills
            .book
            .skills()
            .iter()
            .find(|skill| skill.id == id)
            .cloned()
        else {
            return Ok(());
        };
        skill.enabled = !skill.enabled;
        let enabled = skill.enabled;
        let saved = self.learning_skills.book.upsert(&self.lib.root, &skill)?;
        self.learning_skills.set_book(saved);
        self.learning_skills.notice = if enabled {
            self.ui_lang.text("已恢复标记", "Marcas activadas")
        } else {
            self.ui_lang.text("已暂停标记", "Marcas pausadas")
        }
        .into();
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_toggle_exemplar(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let Some(id) = self.learning_skills.selected.clone() else {
            return Ok(());
        };
        self.learning_skill_change_exemplar(&id, cx)
    }

    pub(super) fn learning_skill_add_exemplar(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if self.learning_skills.is_exemplar(id) {
            return Ok(());
        }
        self.learning_skill_change_exemplar(id, cx)
    }

    fn learning_skill_change_exemplar(&mut self, id: &str, cx: &mut Context<Self>) -> Result<()> {
        let enabled = learning_skill_extract::toggle_exemplar(
            &self.lib,
            id,
            self.learning_skills.book.skills(),
        )?;
        self.learning_skills.exemplar_ids = learning_skill_extract::load_exemplar_ids(&self.lib);
        self.learning_skills.notice = if enabled {
            self.ui_lang
                .text("已设为风格范例", "Marcada como ejemplo de estilo")
        } else {
            self.ui_lang
                .text("已取消风格范例", "Ejemplo de estilo quitado")
        }
        .into();
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_remove_exemplar(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let remaining: Vec<String> = learning_skill_extract::load_exemplar_ids(&self.lib)
            .into_iter()
            .filter(|existing| existing != id)
            .collect();
        learning_skill_extract::save_exemplar_ids(&self.lib, &remaining)?;
        self.learning_skills.exemplar_ids = remaining;
        self.learning_skills.notice = self
            .ui_lang
            .text("已取消风格范例", "Ejemplo de estilo quitado")
            .into();
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_toggle_knowledge_rules(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stored = learning_skill_extract::load_constraints(&self.lib);
        self.learning_skills.constraints_custom =
            learning_skill_extract::is_custom_constraints(&self.lib);
        self.learning_skills.heuristic_prompt_custom =
            heuristic::is_custom_system_prompt(&self.lib);
        self.learning_skills.compiler_config = heuristic::load_compiler_config(&self.lib);
        self.learning_skills.agy_available = heuristic::find_agy_binary().is_some();
        self.learning_skills.exemplar_ids = learning_skill_extract::load_exemplar_ids(&self.lib);
        self.set(InputKey::SkillPromptConstraints, stored, window, cx);
        let prompt = heuristic::load_system_prompt(&self.lib);
        self.set(InputKey::SkillHeuristicPrompt, prompt, window, cx);
        let owner = cx.entity().downgrade();
        let ui = self.ui_lang;
        window.open_sheet(cx, move |sheet, window, cx| {
            let sheet = sheet
                .title(ui.text("规则与范例", "Reglas y ejemplos"))
                .size(window.viewport_size().width.min(px(450.)));
            match owner.update(cx, |this, cx| this.learning_skill_rules_drawer(cx)) {
                Ok(content) => sheet.child(content),
                Err(_) => sheet,
            }
        });
    }

    pub(super) fn learning_skill_save_heuristic_prompt(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let raw = self.value(InputKey::SkillHeuristicPrompt, cx);
        heuristic::save_system_prompt(&self.lib, &raw)?;
        self.learning_skills.heuristic_prompt_custom =
            heuristic::is_custom_system_prompt(&self.lib);
        let active = heuristic::load_system_prompt(&self.lib);
        self.set(InputKey::SkillHeuristicPrompt, active, window, cx);
        let notice = if raw.trim().is_empty() {
            self.ui_lang
                .text(
                    "已恢复默认本地规则编译 Prompt",
                    "Prompt de compilación restaurado",
                )
                .to_string()
        } else {
            self.ui_lang
                .text(
                    "本地规则编译 Prompt 已保存",
                    "Prompt de compilación guardado",
                )
                .to_string()
        };
        self.learning_skills.notice = notice.clone();
        self.report_status(FeedbackKind::Info, notice);
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_reset_heuristic_prompt(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        heuristic::save_system_prompt(&self.lib, "")?;
        self.learning_skills.heuristic_prompt_custom =
            heuristic::is_custom_system_prompt(&self.lib);
        self.set(
            InputKey::SkillHeuristicPrompt,
            heuristic::default_system_prompt(),
            window,
            cx,
        );
        let notice = self
            .ui_lang
            .text(
                "已恢复默认本地规则编译 Prompt",
                "Prompt de compilación restaurado",
            )
            .to_string();
        self.learning_skills.notice = notice.clone();
        self.report_status(FeedbackKind::Info, notice);
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_set_heuristic_compiler_backend(
        &mut self,
        backend: heuristic::HeuristicCompilerBackend,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let mut config = self.learning_skills.compiler_config.clone();
        config.backend = backend;
        heuristic::save_compiler_config(&self.lib, &config)?;
        self.learning_skills.compiler_config = heuristic::load_compiler_config(&self.lib);
        let notice = match backend {
            heuristic::HeuristicCompilerBackend::DefaultAi => self.ui_lang.text(
                "本地规则编译引擎已设为默认 AI 模型",
                "Motor de compilación: IA predeterminada",
            ),
            heuristic::HeuristicCompilerBackend::AgyCli => self.ui_lang.text(
                "本地规则编译引擎已设为本机 agy CLI",
                "Motor de compilación: agy CLI local",
            ),
        }
        .to_string();
        self.learning_skills.notice = notice.clone();
        self.report_status(FeedbackKind::Info, notice);
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_set_heuristic_agy_model(
        &mut self,
        model: String,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let mut config = self.learning_skills.compiler_config.clone();
        config.agy_model = model;
        heuristic::save_compiler_config(&self.lib, &config)?;
        self.learning_skills.compiler_config = heuristic::load_compiler_config(&self.lib);
        let notice = self
            .ui_lang
            .text("本机 agy CLI 模型已更新", "Modelo de agy CLI actualizado")
            .to_string();
        self.learning_skills.notice = notice.clone();
        self.report_status(FeedbackKind::Info, notice);
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_optimize_selected(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.learning_skill_start_optimize(None, cx)
    }

    pub(super) fn learning_skill_optimize_selected_with_feedback(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let feedback = self
            .value(InputKey::SkillRewriteFeedback, cx)
            .trim()
            .to_string();
        if feedback.is_empty() {
            self.learning_skills.notice = self
                .ui_lang
                .text(
                    "请先输入一句修改意见，再按意见重优化",
                    "Escribe primero una indicación para reoptimizar",
                )
                .into();
            cx.notify();
            return Ok(());
        }
        self.learning_skill_start_optimize(Some(feedback), cx)
    }

    pub(super) fn learning_skill_promote_optimize_feedback(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let feedback = self
            .value(InputKey::SkillRewriteFeedback, cx)
            .trim()
            .to_string();
        if feedback.is_empty() {
            self.learning_skills.notice = self
                .ui_lang
                .text("请先输入要记入规则的意见", "Escribe una indicación primero")
                .into();
            cx.notify();
            return Ok(());
        }
        let updated = learning_skill_extract::append_feedback_to_constraints(&self.lib, &feedback)?;
        self.learning_skills.constraints_custom =
            learning_skill_extract::is_custom_constraints(&self.lib);
        self.set(InputKey::SkillPromptConstraints, updated, window, cx);
        self.learning_skills.notice = self
            .ui_lang
            .text(
                "已记入默认生成规则，后续生成与优化都会生效",
                "Añadido a las reglas predeterminadas de generación y optimización",
            )
            .into();
        cx.notify();
        Ok(())
    }

    fn learning_skill_start_optimize(
        &mut self,
        feedback: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(id) = self.learning_skills.selected.clone() else {
            return Ok(());
        };
        if feedback.is_none() && self.learning_skills.optimization.is_running_for(&id) {
            self.learning_skills.optimization.cancel();
            self.learning_skills.notice = self
                .ui_lang
                .text("已取消优化", "Optimización cancelada")
                .into();
            cx.notify();
            return Ok(());
        }
        let Some(skill) = self
            .learning_skills
            .book
            .skills()
            .iter()
            .find(|skill| skill.id == id)
            .cloned()
        else {
            return Ok(());
        };
        self.learning_skills.optimization.cancel();
        let using_custom_rules = learning_skill_extract::is_custom_constraints(&self.lib);
        let samples = sample_occurrences_for_optimize(&skill, &self.learning_skills.detail);
        let exemplars = learning_skill_extract::collect_exemplars(
            &self.lib,
            self.learning_skills.book.skills(),
            Some(&skill.id),
        );
        let exemplar_titles = exemplars
            .iter()
            .map(|item| item.title.clone())
            .collect::<Vec<_>>();
        let feedback_used = feedback.clone().unwrap_or_default();
        let cancel = process::cancel_token();
        let (tx, rx) = mpsc::channel::<std::result::Result<(Skill, usize), String>>();
        let lib = self.lib.clone();
        let root = self.lib.root.clone();
        let job_skill = skill.clone();
        let job_cancel = cancel.clone();
        let job_feedback = feedback;
        let spawned = std::thread::Builder::new()
            .name("clarora-skill-optimize".into())
            .spawn(move || {
                let result = {
                    let mut samples = samples;
                    if job_skill.match_mode == MatchMode::Lexical
                        && samples.is_empty()
                        && !job_skill.patterns.is_empty()
                        && !job_cancel.load(Ordering::SeqCst)
                        && let Ok(scan) = occurrences::scan(&lib, &job_skill.patterns, &job_cancel)
                    {
                        for occurrence in scan.occurrences {
                            let text = occurrence.text.trim().to_string();
                            if !text.is_empty() && !samples.contains(&text) {
                                samples.push(text);
                                if samples.len() >= 5 {
                                    break;
                                }
                            }
                        }
                    }
                    let used_samples = samples.len().min(5);
                    learning_skill_extract::optimize_skill_with_feedback(
                        &lib,
                        &job_skill,
                        &samples,
                        &exemplars,
                        job_feedback.as_deref(),
                        &job_cancel,
                    )
                    .map(|optimized| (optimized, used_samples))
                }
                .map_err(|error| format!("{error:#}"));
                let _ = tx.send(result);
            });
        match spawned {
            Ok(_) => {
                self.learning_skills.optimization.job = Some(OptimizationJob {
                    skill_id: id.clone(),
                    root,
                    cancel,
                    rx,
                });
                self.learning_skills.optimization.target_id = Some(id);
                self.learning_skills.optimization.result = None;
                self.learning_skills.optimization.error.clear();
                self.learning_skills.optimization.using_custom_rules = using_custom_rules;
                self.learning_skills.optimization.exemplar_titles = exemplar_titles;
                self.learning_skills.optimization.sample_count = 0;
                self.learning_skills.optimization.feedback_used = feedback_used;
                self.learning_skills.notice = self
                    .ui_lang
                    .text("正在优化 Skill…", "Optimizando la Skill…")
                    .into();
            }
            Err(error) => {
                let message = match self.ui_lang {
                    UiLang::Zh => format!("无法启动优化任务：{error}"),
                    UiLang::Es => format!("No se pudo iniciar la optimización: {error}"),
                };
                self.learning_skills.optimization.target_id = Some(id);
                self.learning_skills.optimization.result = None;
                self.learning_skills.optimization.error = message.clone();
                self.report_status(FeedbackKind::Error, message);
            }
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn poll_learning_skill_optimization(&mut self, cx: &mut Context<Self>) -> bool {
        let received = {
            let Some(job) = self.learning_skills.optimization.job.as_ref() else {
                return false;
            };
            match job.rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => Err("优化任务意外中断".to_string()),
            }
        };
        let Some(job) = self.learning_skills.optimization.job.take() else {
            return false;
        };
        let stale = self.page != "skills"
            || self.learning_skills.editing
            || self.lib.root != job.root
            || self.learning_skills.selected.as_deref() != Some(job.skill_id.as_str())
            || job.cancel.load(Ordering::SeqCst);
        if stale {
            self.learning_skills.optimization.discard_result();
            cx.notify();
            return true;
        }
        match received {
            Ok((skill, used_samples)) if skill.id == job.skill_id => {
                self.learning_skills.optimization.target_id = Some(job.skill_id);
                self.learning_skills.optimization.result = Some(skill);
                self.learning_skills.optimization.sample_count = used_samples;
                self.learning_skills.optimization.error.clear();
                self.learning_skills.notice = self
                    .ui_lang
                    .text(
                        "优化建议已生成，请确认是否采纳",
                        "Sugerencia de optimización lista; confirma si deseas aplicarla",
                    )
                    .into();
            }
            Ok(_) => {
                let message = "模型返回了不匹配的 Skill ID，已丢弃优化结果".to_string();
                self.learning_skills.optimization.target_id = Some(job.skill_id);
                self.learning_skills.optimization.result = None;
                self.learning_skills.optimization.error = message.clone();
                self.report_status(FeedbackKind::Error, message);
            }
            Err(error) => {
                let cancelled = job.cancel.load(Ordering::SeqCst) || error == "已取消";
                self.learning_skills.optimization.target_id = Some(job.skill_id);
                self.learning_skills.optimization.result = None;
                if cancelled {
                    self.learning_skills.optimization.error.clear();
                    self.learning_skills.notice = self
                        .ui_lang
                        .text("已取消优化", "Optimización cancelada")
                        .into();
                } else {
                    self.learning_skills.optimization.error = error.clone();
                    self.report_status(FeedbackKind::Error, format!("优化失败：{error}"));
                }
            }
        }
        cx.notify();
        true
    }

    pub(super) fn learning_skill_accept_optimization(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(proposed) = self.learning_skills.optimization.result.clone() else {
            return Ok(());
        };
        let Some(target_id) = self.learning_skills.optimization.target_id.clone() else {
            return Ok(());
        };
        ensure!(proposed.id == target_id, "优化结果与当前 Skill 不匹配");
        let current = self
            .learning_skills
            .book
            .skills()
            .iter()
            .find(|skill| skill.id == target_id)
            .context("目标 Skill 已不存在，无法采纳优化")?;
        // Only model-editable content comes from the proposal.
        let updated = Skill {
            title: proposed.title,
            summary: proposed.summary,
            examples: proposed.examples,
            patterns: proposed.patterns,
            match_mode: proposed.match_mode,
            prefilter: proposed.prefilter,
            anti_examples: proposed.anti_examples,
            ..current.clone()
        };
        let saved = self.learning_skills.book.upsert(&self.lib.root, &updated)?;
        self.learning_skills.set_book(saved);
        self.learning_skills.optimization.discard_result();
        self.learning_skills.draft_id.clear();
        self.learning_skills.draft_sources = None;
        self.learning_skills.editing = false;
        self.learning_skills.notice = self
            .ui_lang
            .text("已采纳优化", "Optimización aplicada")
            .into();
        self.learning_skills.clear_detail_scan();
        self.learning_skills.clear_draft_scan();
        if let Some(saved) = self
            .learning_skills
            .book
            .skills()
            .iter()
            .find(|skill| skill.id == target_id)
            .cloned()
        {
            self.maybe_auto_compile_heuristic(&saved, cx);
        }
        self.sync_learning_skill_detail_scan();
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_discard_optimization(&mut self, cx: &mut Context<Self>) {
        self.learning_skills.optimization.cancel();
        self.learning_skills.notice = self
            .ui_lang
            .text("已放弃优化", "Optimización descartada")
            .into();
        cx.notify();
    }

    pub(super) fn learning_skill_edit_optimization(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(proposed) = self.learning_skills.optimization.result.clone() else {
            return Ok(());
        };
        let target_id = proposed.id.clone();
        self.learning_skills.optimization.cancel();
        self.learning_skills.selected = Some(target_id.clone());
        self.learning_skills.draft_id = target_id.clone();
        self.learning_skills.draft_sources = None;
        self.learning_skills.editing = true;
        self.learning_skills.confirm_delete = false;
        self.learning_skills.notice.clear();
        self.learning_skills.clear_detail_scan();
        self.learning_skills.clear_draft_scan();
        self.knowledge.selected = Some(knowledge_ui::Selection::Skill(target_id));
        self.load_learning_skill_fields(&proposed, window, cx);
        let raw = self.value(InputKey::SkillPatterns, cx);
        self.learning_skill_draft_input_changed(&raw, cx);
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_delete_prompt(&mut self, cx: &mut Context<Self>) {
        self.learning_skills.confirm_delete = true;
        cx.notify();
    }

    pub(super) fn learning_skill_delete(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let Some(id) = self.learning_skills.selected.clone() else {
            return Ok(());
        };
        let saved = self.learning_skills.book.delete(&self.lib.root, &id)?;
        self.learning_skills.set_book(saved);
        let mut exemplar_ids = learning_skill_extract::load_exemplar_ids(&self.lib);
        exemplar_ids.retain(|exemplar| {
            self.learning_skills
                .book
                .skills()
                .iter()
                .any(|skill| skill.id == *exemplar)
        });
        learning_skill_extract::save_exemplar_ids(&self.lib, &exemplar_ids)?;
        self.learning_skills.exemplar_ids = exemplar_ids;
        self.learning_skills.optimization.cancel();
        self.learning_skills.clear_detail_scan();
        self.learning_skills.clear_draft_scan();
        self.learning_skills.selected = None;
        self.learning_skills.editing = false;
        self.learning_skills.draft_id.clear();
        self.learning_skills.confirm_delete = false;
        self.learning_skills.notice = self.ui_lang.text("已删除", "Eliminado").into();
        self.knowledge.selected = None;
        self.knowledge_ensure_selection_after_skill_change(cx);
        self.sync_learning_skill_detail_scan();
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_open_markdown(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let path = self.lib.root.join(learning_skills::FILE_NAME);
        if !path.exists() {
            std::fs::write(&path, "# 我的学习 Skill\n")
                .with_context(|| format!("failed to create {}", path.display()))?;
            self.reload_learning_skills();
        }
        #[cfg(target_os = "macos")]
        let mut opener = std::process::Command::new("open");
        #[cfg(target_os = "windows")]
        let mut opener = std::process::Command::new("explorer");
        #[cfg(all(unix, not(target_os = "macos")))]
        let mut opener = std::process::Command::new("xdg-open");
        opener
            .arg(&path)
            .spawn()
            .with_context(|| format!("failed to open {}", path.display()))?;
        cx.notify();
        Ok(())
    }

    /// Byte ranges of Skill matches in `text` for precise inline underlines,
    /// sorted and merged into strictly ascending non-overlapping ranges.
    pub(super) fn skill_match_ranges(&self, text: &str) -> Vec<std::ops::Range<usize>> {
        if text.trim().is_empty() {
            return Vec::new();
        }
        let matches = self.learning_skills.cached_matches_arc(text);
        let mut ranges = matches
            .iter()
            .map(|hit| hit.range.clone())
            .filter(|range| range.start < range.end)
            .collect::<Vec<_>>();
        ranges.sort_by(|a, b| a.start.cmp(&b.start).then(a.end.cmp(&b.end)));
        let mut merged: Vec<std::ops::Range<usize>> = Vec::with_capacity(ranges.len());
        for range in ranges {
            if let Some(last) = merged.last_mut()
                && range.start <= last.end
            {
                last.end = last.end.max(range.end);
                continue;
            }
            merged.push(range);
        }
        merged
    }

    /// One flag per whitespace-separated word, aligned with `subtitles::words`
    /// and `annotations::word_byte_spans`, for purple Skill underlines on
    /// word-rendered audio/video subtitle cells.
    pub(super) fn skill_word_matches(&self, text: &str) -> Vec<bool> {
        if text.trim().is_empty() {
            return Vec::new();
        }
        let spans = clarora_gpui::annotations::word_byte_spans(text);
        let matches = self.learning_skills.cached_matches_arc(text);
        if matches.is_empty() {
            return vec![false; spans.len()];
        }
        spans
            .iter()
            .map(|span| {
                matches
                    .iter()
                    .any(|hit| hit.range.start < span.end && hit.range.end > span.start)
            })
            .collect()
    }

    /// Wrap a purple-underlined word or phrase element in a clickable Skill
    /// popover for the Skill(s) overlapping `word_range` in `original`.
    /// Refuses opening after a drag-selection gesture and optionally pauses
    /// active media playback when opened.
    pub(super) fn learning_skill_word_popover(
        &self,
        popover_id: String,
        original: &str,
        word_range: std::ops::Range<usize>,
        trigger: impl IntoElement + 'static,
        pause_media_on_open: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.learning_skill_word_popover_with_annotation(
            popover_id,
            original,
            word_range,
            None,
            trigger,
            pause_media_on_open,
            cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn learning_skill_word_popover_with_annotation(
        &self,
        popover_id: String,
        original: &str,
        word_range: std::ops::Range<usize>,
        annotation: Option<PopoverAnnotation>,
        trigger: impl IntoElement + 'static,
        pause_media_on_open: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let all_matches = self.learning_skills.cached_matches_arc(original);
        let matches = all_matches
            .iter()
            .filter(|hit| hit.range.start < word_range.end && hit.range.end > word_range.start)
            .cloned()
            .collect::<Vec<_>>();
        let (skills, matched_phrases) = self.collect_matched_skills(original, &matches);
        if skills.is_empty() {
            return trigger.into_any_element();
        }
        self.build_skill_popover(
            popover_id,
            skills,
            matched_phrases,
            original,
            annotation,
            trigger,
            false,
            true,
            pause_media_on_open,
            cx,
        )
    }

    fn collect_matched_skills(
        &self,
        original: &str,
        matches: &[learning_skills::SkillMatch],
    ) -> (Vec<Skill>, Vec<String>) {
        let mut seen = std::collections::HashSet::new();
        let mut ids = Vec::new();
        let mut phrase_seen = std::collections::HashSet::new();
        let mut matched_phrases = Vec::new();
        for hit in matches {
            if seen.insert(hit.id.clone()) {
                ids.push(hit.id.clone());
            }
            if let Some(phrase) = original.get(hit.range.clone()) {
                let phrase = phrase.trim();
                if !phrase.is_empty() && phrase_seen.insert(phrase.to_lowercase()) {
                    matched_phrases.push(phrase.to_string());
                }
            }
        }
        let skills = ids
            .iter()
            .filter_map(|id| {
                self.learning_skills
                    .book
                    .skills()
                    .iter()
                    .find(|skill| &skill.id == id)
                    .cloned()
            })
            .collect::<Vec<_>>();
        (skills, matched_phrases)
    }

    #[allow(clippy::too_many_arguments)]
    fn build_skill_popover(
        &self,
        hint_key: String,
        skills: Vec<Skill>,
        matched_phrases: Vec<String>,
        original: &str,
        annotation: Option<PopoverAnnotation>,
        trigger: impl IntoElement + 'static,
        stop_mouse_down: bool,
        controlled_word: bool,
        pause_media_on_open: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let purple = design::skill_accent(cx);
        let ann_accent = design::annotation_accent(cx);
        let original_sentence = original.trim().to_string();
        let view = cx.entity().downgrade();
        let open_view = view.clone();
        let open_id = hint_key.clone();
        let is_open = controlled_word
            && self.learning_skills.open_word_popover.as_deref() == Some(hint_key.as_str());
        let popover_id = hint_key.clone();
        let mut popover = Popover::new(SharedString::from(popover_id))
            .anchor(gpui::Anchor::TopLeft)
            .trigger(SkillWordTrigger {
                child: trigger.into_any_element(),
                selected: is_open,
            });
        if controlled_word {
            popover = popover.open(is_open).on_open_change(move |&open, _, cx| {
                if let Some(view) = open_view.upgrade() {
                    let id = open_id.clone();
                    view.update(cx, |this, cx| {
                        if open {
                            // Dragging across an underlined word to select text
                            // must not pop open the Skill overlay.
                            if this.subtitle_dragged() {
                                return;
                            }
                            this.learning_skills.open_word_popover = Some(id);
                            if pause_media_on_open {
                                this.media.player.set("pause", "yes");
                            }
                        } else if this.learning_skills.open_word_popover.as_deref()
                            == Some(id.as_str())
                        {
                            this.learning_skills.open_word_popover = None;
                        }
                        cx.notify();
                    });
                }
            });
        }
        div()
            .id(SharedString::from(hint_key.clone()))
            .flex_none()
            // Opening, focusing or clicking a hint must not reach the
            // host's playback/shortcut handlers; underlines stay owned by
            // the material renderer.
            .when(stop_mouse_down, |el| {
                el.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                )
            })
            .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .child(popover.content(move |_, _, cx| {
                        let popover_muted = cx.theme().muted;
                        let popover_muted_fg = cx.theme().muted_foreground;
                        let popover_border = cx.theme().border;
                        let mut content = div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .min_w(px(280.))
                            .max_w(px(420.));
                        if let Some(ann) = annotation.clone() {
                            let ann_view = view.clone();
                            let edit_action = ann.edit_action.clone();
                            content = content.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .p_2()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(ann_accent.opacity(0.45))
                                    .bg(ann_accent.opacity(0.08))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_semibold()
                                                    .text_color(ann_accent)
                                                    .child(if ann.quote.trim().is_empty() {
                                                        ui.text("批注", "Nota").to_string()
                                                    } else {
                                                        format!(
                                                            "{} · {}",
                                                            ui.text("批注", "Nota"),
                                                            ann.quote.trim()
                                                        )
                                                    }),
                                            )
                                            .child(
                                                Button::new("skill-popover-edit-annotation")
                                                    .label(ui.text("编辑批注", "Editar nota"))
                                                    .ghost()
                                                    .xsmall()
                                                    .on_click(move |_, window, cx| {
                                                        let _ = ann_view.update(cx, |this, cx| {
                                                            this.learning_skills
                                                                .open_word_popover = None;
                                                            this.handle(
                                                                edit_action.clone(),
                                                                window,
                                                                cx,
                                                            );
                                                        });
                                                    }),
                                            ),
                                    )
                                    .when(!ann.note.trim().is_empty(), |card| {
                                        card.child(
                                            div()
                                                .text_xs()
                                                .whitespace_normal()
                                                .child(ann.note.trim().to_string()),
                                        )
                                    }),
                            )
                            .child(div().h(px(1.)).w_full().bg(popover_border));
                        }
                        content = content.child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(purple)
                                .child(format!(
                                    "{} Skill{}",
                                    skills.len(),
                                    if skills.len() == 1 { "" } else { "s" }
                                )),
                        );
                        if !matched_phrases.is_empty() {
                            content = content.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(popover_muted_fg)
                                            .child(ui.text("命中短语", "Coincidencias")),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap_1p5()
                                            .children(matched_phrases.iter().map(|phrase| {
                                                div()
                                                    .px_2()
                                                    .py_0p5()
                                                    .rounded_full()
                                                    .bg(purple.opacity(0.14))
                                                    .text_xs()
                                                    .text_color(purple)
                                                    .child(phrase.clone())
                                            })),
                                    ),
                            );
                        }
                        let search = matched_phrases.first().filter(|phrase| phrase.chars().count() <= 120);
                        content.when_some(search, |body, phrase| {
                            let view = view.clone();
                            let phrase = phrase.clone();
                            body.child(Button::new("skill-search-phrase")
                                .label(ui.text("在资料中对照听", "Buscar en mis materiales")).ghost().small()
                                .on_click(move |_, window, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        this.handle(Action::Sentence(crate::sentence_search_ui::Command::OpenPhrase(
                                            phrase.clone())), window, cx);
                                    });
                                }))
                        }).children(skills.iter().map(|skill| {
                            let id = skill.id.clone();
                            let pause_id = skill.id.clone();
                            let view = view.clone();
                            let pause_view = view.clone();
                            let mark_view = view.clone();
                            let mark_id = skill.id.clone();
                            let mark_sentence = original_sentence.clone();
                            let can_mark = !mark_sentence.is_empty()
                                && mark_sentence.chars().count() <= 180
                                && skill.anti_examples.len() < MAX_ANTI_EXAMPLES
                                && !skill
                                    .anti_examples
                                    .iter()
                                    .any(|anti| anti.trim() == mark_sentence)
                                && (skill.match_mode == MatchMode::Grammar
                                    || !skill.anti_examples.is_empty());
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .p_2()
                                .rounded_md()
                                .bg(popover_muted)
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .child(skill.title.clone()),
                                )
                                .when(!skill.summary.is_empty(), |row| {
                                    row.child(
                                        div()
                                            .text_xs()
                                            .text_color(popover_muted_fg)
                                            .child(skill.summary.clone()),
                                    )
                                })
                                .when(!skill.examples.is_empty(), |row| {
                                    row.child(
                                        div().flex().flex_col().gap_1().children(
                                            skill.examples.iter().take(2).map(|example| {
                                                div()
                                                    .text_xs()
                                                    .text_color(popover_muted_fg)
                                                    .child(format!("· {example}"))
                                            }),
                                        ),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .flex_wrap()
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "{hint_key}-details-{id}"
                                            )))
                                            .label(ui.text("查看详情", "Ver detalle"))
                                            .small()
                                            .on_click(move |_, window, cx| {
                                                if let Some(view) = view.upgrade() {
                                                    view.update(cx, |this, cx| {
                                                        this.handle(
                                                            Action::Skill(
                                                                crate::domains::skills::Command::Open(
                                                                    id.clone(),
                                                                ),
                                                            ),
                                                            window,
                                                            cx,
                                                        )
                                                    });
                                                }
                                            }),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "{hint_key}-pause-{pause_id}"
                                            )))
                                            .label(if skill.enabled {
                                                ui.text("暂停标记", "Pausar marcas")
                                            } else {
                                                ui.text("恢复标记", "Activar marcas")
                                            })
                                            .small()
                                            .ghost()
                                            .on_click(move |_, window, cx| {
                                                if let Some(view) = pause_view.upgrade() {
                                                    view.update(cx, |this, cx| {
                                                        this.handle(
                                                            Action::Skill(
                                                                crate::domains::skills::Command::ToggleEnabledById(
                                                                    pause_id.clone(),
                                                                ),
                                                            ),
                                                            window,
                                                            cx,
                                                        )
                                                    });
                                                }
                                            }),
                                        )
                                        .when(can_mark, |row| {
                                            row.child(
                                                Button::new(SharedString::from(format!(
                                                    "{hint_key}-false-positive-{mark_id}"
                                                )))
                                                .label(ui.text("这里不算", "No contar"))
                                                .small()
                                                .ghost()
                                                .on_click(move |_, window, cx| {
                                                    if let Some(view) = mark_view.upgrade() {
                                                        view.update(cx, |this, cx| {
                                                            this.handle(
                                                                Action::Skill(
                                                                    crate::domains::skills::Command::MarkAntiExample(
                                                                        mark_id.clone(),
                                                                        mark_sentence.clone(),
                                                                    ),
                                                                ),
                                                                window,
                                                                cx,
                                                            );
                                                        });
                                                    }
                                                }),
                                            )
                                        }),
                                )
                        }))
                    }),
            )
            .into_any_element()
    }

    /// One clickable Skill label for a material line. Matching uses the cached
    /// book so rendering never reads the Markdown file.
    pub(super) fn learning_skill_hint(
        &self,
        location: &str,
        original: &str,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let matches = self.learning_skills.cached_matches_arc(original);
        let (skills, matched_phrases) = self.collect_matched_skills(original, &matches);
        if skills.is_empty() {
            return None;
        }
        let ids = skills
            .iter()
            .map(|skill| skill.id.as_str())
            .collect::<Vec<_>>();
        let ui = self.ui_lang;
        let hint_key = format!("skill-hint-{location}-{}", ids.join("-"));
        let purple = design::skill_accent(cx);
        let label = if skills.len() > 1 {
            format!("✦ {} Skills", skills.len())
        } else {
            let title = skills[0].title.trim();
            if title.is_empty() {
                ui.text("Skill", "Skill").to_string()
            } else {
                let mut chars = title.chars();
                let short: String = chars.by_ref().take(22).collect();
                if chars.next().is_some() {
                    format!("✦ {short}…")
                } else {
                    format!("✦ {short}")
                }
            }
        };
        let trigger = Button::new(SharedString::from(format!("{hint_key}-trigger")))
            .label(label)
            .small()
            .tab_stop(true)
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(cx.theme().background.blend(purple.opacity(0.10)))
                    .foreground(purple)
                    .hover(cx.theme().background.blend(purple.opacity(0.16)))
                    .active(cx.theme().background.blend(purple.opacity(0.20))),
            );
        Some(self.build_skill_popover(
            hint_key,
            skills,
            matched_phrases,
            original,
            None,
            trigger,
            true,
            false,
            false,
            cx,
        ))
    }

    pub(super) fn learning_skill_toggle_occurrences_expand(&mut self, cx: &mut Context<Self>) {
        if self.learning_skills.detail.result.is_none() {
            return;
        }
        self.learning_skills.detail.expanded = !self.learning_skills.detail.expanded;
        cx.notify();
    }

    pub(super) fn learning_skill_set_occurrence_filter(
        &mut self,
        tag: &str,
        cx: &mut Context<Self>,
    ) {
        let filter = match tag {
            "all" | "" => None,
            other => match OccurrenceKind::from_tag(other) {
                Some(kind) => Some(kind),
                None => return,
            },
        };
        let changed = self.learning_skills.detail.kind_filter != filter;
        self.learning_skills.detail.kind_filter = filter;
        if changed {
            let hides_audition =
                self.learning_skills
                    .detail
                    .audition_occurrence
                    .is_some_and(|index| {
                        self.learning_skills
                            .detail
                            .result
                            .as_ref()
                            .and_then(|result| result.occurrences.get(index))
                            .is_none_or(|occurrence| {
                                filter.is_some_and(|kind| occurrence.kind != kind)
                            })
                    });
            if hides_audition {
                self.learning_skills.stop_audition();
            }
        }
        cx.notify();
    }

    pub(super) fn learning_skill_toggle_draft_preview(&mut self, cx: &mut Context<Self>) {
        let has_hits = self
            .learning_skills
            .draft
            .result
            .as_ref()
            .is_some_and(|result| result.total_hits > 0);
        if !has_hits || self.learning_skills.draft_busy() {
            return;
        }
        self.learning_skills.draft.expanded = !self.learning_skills.draft.expanded;
        cx.notify();
    }

    pub(super) fn learning_skill_toggle_occurrence_audition(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(occurrence) = self
            .learning_skills
            .detail
            .result
            .as_ref()
            .and_then(|result| result.occurrences.get(index))
            .cloned()
        else {
            return Ok(());
        };
        let Some(hit) = occurrence.audition.clone() else {
            return Ok(());
        };
        if self.learning_skills.audition_active(index) {
            self.learning_skills.stop_audition();
            cx.notify();
            return Ok(());
        }
        self.learning_skills.stop_audition();
        if !occurrence.media_available || !hit.path.is_file() {
            self.report_status(
                FeedbackKind::Error,
                self.ui_lang
                    .text(
                        "媒体文件已不存在，无法试听这一句",
                        "El archivo multimedia ya no existe; no se puede escuchar esta frase",
                    )
                    .into(),
            );
            cx.notify();
            return Ok(());
        }
        let hits = vec![hit];
        let state = &mut self.learning_skills.detail;
        if state.audition.is_none() {
            state.audition = Some(Audition::new(Player::new()));
        }
        let queue = state.audition.as_mut().expect("audition player installed");
        queue.autoplay = false;
        queue.repeats = 1;
        if let Err(error) = queue.select(&hits, 0) {
            queue.stop();
            self.report_status(FeedbackKind::Error, format!("试听失败：{error:#}"));
        } else {
            state.audition_hits = hits;
            state.audition_occurrence = Some(index);
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_locate_occurrence(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let occurrence = self
            .learning_skills
            .detail
            .result
            .as_ref()
            .and_then(|result| result.occurrences.get(index))
            .cloned()
            .context("该条原文位置已变化，请重新扫描")?;
        self.learning_skills.stop_audition();
        match occurrence.target {
            OccurrenceTarget::Audio {
                audio_id,
                practice_id,
                start,
                ..
            } => {
                let rows = self.lib.rows(
                    "SELECT id,practice_id,audio_uri FROM listening_audios WHERE id=?",
                    &[audio_id.clone().into()],
                )?;
                let Some(row) = rows.first().cloned() else {
                    self.report_status(
                        FeedbackKind::Error,
                        self.ui_lang
                            .text(
                                "原音频已不在音频库中，无法定位原文",
                                "El audio original ya no está en la biblioteca",
                            )
                            .into(),
                    );
                    cx.notify();
                    return Ok(());
                };
                let path = PathBuf::from(text(&row, "audio_uri"));
                if !path.is_file() {
                    self.report_status(
                        FeedbackKind::Error,
                        self.ui_lang
                            .text(
                                "原音频文件已不存在，无法定位原文",
                                "El archivo de audio original ya no existe",
                            )
                            .into(),
                    );
                    cx.notify();
                    return Ok(());
                }
                let practice = {
                    let value = text(&row, "practice_id");
                    if value.trim().is_empty() {
                        practice_id
                    } else {
                        value
                    }
                };
                self.lib.set_setting("library_group", &practice)?;
                self.audio.practice_id = practice;
                crate::domains::navigate(self, "listening".into(), true, window, cx)?;
                self.open_audio(&row);
                self.audio.pending_repeat_pause = Some(true);
                self.audio.pending_repeat_position = Some(start);
                self.media.player.set("pause", "yes");
                self.media.player.command([
                    "seek".into(),
                    start.to_string(),
                    "absolute+exact".into(),
                ]);
                self.report_status(
                    FeedbackKind::Info,
                    self.ui_lang
                        .text("已定位到原文音频片段", "Ubicado en el audio original")
                        .into(),
                );
            }
            OccurrenceTarget::Video { path, start, .. } => {
                let collection = video_library::Collection::load_read_only(&self.lib)?;
                let Some(path) = collection.resolve_media_path(&path) else {
                    self.report_status(
                        FeedbackKind::Error,
                        self.ui_lang
                            .text(
                                "原视频已不在视频库中，无法定位原文",
                                "El vídeo original ya no está en la biblioteca",
                            )
                            .into(),
                    );
                    cx.notify();
                    return Ok(());
                };
                if !path.is_file() {
                    self.report_status(
                        FeedbackKind::Error,
                        self.ui_lang
                            .text(
                                "原视频文件已不存在，无法定位原文",
                                "El archivo de vídeo original ya no existe",
                            )
                            .into(),
                    );
                    cx.notify();
                    return Ok(());
                }
                crate::domains::navigate(self, "video".into(), true, window, cx)?;
                if self.open_at(path, start, true) {
                    self.video.tools_open = false;
                    self.report_status(
                        FeedbackKind::Info,
                        self.ui_lang
                            .text("已定位到原文视频片段", "Ubicado en el vídeo original")
                            .into(),
                    );
                } else {
                    self.report_status(
                        FeedbackKind::Error,
                        self.ui_lang
                            .text(
                                "无法打开原文视频，请重新选择视频",
                                "No se pudo abrir el vídeo original",
                            )
                            .into(),
                    );
                }
            }
            OccurrenceTarget::Card { kind, id } => {
                let filter = match kind.as_str() {
                    "word" | "sentence" | "clip" | "video" | "ai" => kind.clone(),
                    _ => "all".to_string(),
                };
                crate::domains::navigate(self, "flashcard".into(), true, window, cx)?;
                self.due = false;
                self.saved_only = false;
                self.card_filter = filter;
                self.pending_card_focus = Some(id);
                self.restore_flashcard_position = false;
                self.loads.play_pending = true;
                self.refresh();
                self.report_status(
                    FeedbackKind::Info,
                    self.ui_lang
                        .text("已定位到对应闪卡", "Ubicado en la tarjeta correspondiente")
                        .into(),
                );
            }
            OccurrenceTarget::Annotation { id } => {
                self.knowledge.filter = knowledge_ui::Filter::Annotation;
                if !self
                    .knowledge
                    .annotations
                    .iter()
                    .any(|entry| entry.id == id)
                {
                    self.knowledge.reload(&self.lib);
                }
                let exists = self
                    .knowledge
                    .annotations
                    .iter()
                    .any(|entry| entry.id == id);
                if exists {
                    self.knowledge_select_annotation(&id, cx);
                    self.report_status(
                        FeedbackKind::Info,
                        self.ui_lang
                            .text("已切换到原批注", "Se muestra la anotación original")
                            .into(),
                    );
                } else {
                    self.report_status(
                        FeedbackKind::Error,
                        self.ui_lang
                            .text(
                                "原批注已不存在，无法定位",
                                "La anotación original ya no existe",
                            )
                            .into(),
                    );
                }
            }
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_detail(
        &self,
        skill: &Skill,
        confirm_delete: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let is_exemplar = self.learning_skills.is_exemplar(&skill.id);
        let optimizing = self.learning_skills.optimization.is_running_for(&skill.id);
        let optimization_result = self
            .learning_skills
            .optimization
            .result
            .as_ref()
            .filter(|_| {
                self.learning_skills.optimization.target_id.as_deref() == Some(skill.id.as_str())
            });
        let optimization_error = (self.learning_skills.optimization.target_id.as_deref()
            == Some(skill.id.as_str()))
        .then_some(self.learning_skills.optimization.error.as_str())
        .filter(|error| !error.is_empty());
        let skill_id = skill.id.clone();
        let list = |key: &str, title: &str, values: &[String]| {
            let mut block = div().flex().flex_col().gap_1().child(
                div()
                    .text_xs()
                    .font_semibold()
                    .text_color(cx.theme().muted_foreground)
                    .child(title.to_string()),
            );
            if values.is_empty() {
                block = block.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("—"),
                );
            }
            for (idx, value) in values.iter().enumerate() {
                block = block.child(div().text_sm().child(selectable_plain_text(
                    format!("skill-detail-{skill_id}-{key}-{idx}"),
                    value,
                )));
            }
            block
        };
        let owner = cx.entity().downgrade();
        let expression = knowledge_ui::skill_expression(skill);
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .p_6()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        self.button(
                            "skill-toggle",
                            if skill.enabled {
                                ui.text("● 自动标记中", "● Marcas activas")
                            } else {
                                ui.text("标记已暂停", "Marcas pausadas")
                            },
                            Action::Skill(Command::ToggleEnabled),
                            cx,
                        )
                        .ghost()
                        .selected(skill.enabled)
                        .tooltip(ui.text("切换自动标记", "Cambiar marcado automático")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .child(
                                self.button(
                                    "skill-edit",
                                    ui.text("编辑", "Editar"),
                                    Action::Skill(Command::Edit),
                                    cx,
                                )
                                .ghost(),
                            )
                            .child(
                                self.button(
                                    "skill-optimize",
                                    if optimizing {
                                        ui.text("取消优化", "Cancelar optimización")
                                    } else {
                                        ui.text("✦ 优化", "✦ Optimizar")
                                    },
                                    Action::Skill(Command::OptimizeSelected),
                                    cx,
                                )
                                .ghost(),
                            )
                            .child(
                                Button::new("skill-more")
                                    .label("…")
                                    .ghost()
                                    .small()
                                    .tooltip(ui.text("更多 Skill 操作", "Más acciones de la Skill"))
                                    .dropdown_menu_with_anchor(
                                        Anchor::BottomRight,
                                        move |menu, _, _| {
                                            menu.item(card_menu_action_item(
                                                owner.clone(),
                                                if is_exemplar {
                                                    ui.text(
                                                        "取消风格范例",
                                                        "Quitar ejemplo de estilo",
                                                    )
                                                } else {
                                                    ui.text(
                                                        "设为风格范例",
                                                        "Usar como ejemplo de estilo",
                                                    )
                                                },
                                                Action::Skill(Command::ToggleExemplar),
                                                is_exemplar,
                                            ))
                                            .item(
                                                card_menu_action_item(
                                                    owner.clone(),
                                                    ui.text("删除 Skill", "Eliminar Skill"),
                                                    Action::Skill(Command::DeletePrompt),
                                                    false,
                                                ),
                                            )
                                        },
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .text_3xl()
                    .font_semibold()
                    .child(selectable_plain_text(
                        format!("skill-detail-{skill_id}-expression"),
                        expression,
                    )),
            )
            .when(expression != skill.title, |view| {
                view.child(div().text_color(cx.theme().muted_foreground).child(
                    selectable_plain_text(format!("skill-detail-{skill_id}-title"), &skill.title),
                ))
            })
            .when(confirm_delete, |view| {
                view.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(self.button(
                            "skill-delete",
                            ui.text("确认删除", "Confirmar eliminación"),
                            Action::Skill(Command::DeleteConfirm),
                            cx,
                        ))
                        .child(self.button(
                            "skill-delete-cancel",
                            ui.text("取消", "Cancelar"),
                            Action::Skill(Command::CancelEdit),
                            cx,
                        )),
                )
            })
            .when_some(optimization_result, |view, proposed| {
                view.child(self.learning_skill_optimization_card(skill, proposed, cx))
            })
            .when_some(optimization_error, |view, error| {
                view.child(div().text_sm().text_color(cx.theme().danger).child(format!(
                    "{}: {error}",
                    ui.text("优化失败", "Error de optimización")
                )))
            })
            .when(confirm_delete, |view| {
                view.child(div().text_sm().text_color(cx.theme().danger).child(ui.text(
                    "确认删除这条 Skill？来源资料不会被删除。",
                    "¿Eliminar esta Skill? Los materiales de origen no se eliminarán.",
                )))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text("用法", "Uso")),
                    )
                    .child(if skill.summary.is_empty() {
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("—")
                            .into_any_element()
                    } else {
                        div()
                            .text_sm()
                            .child(selectable_plain_text(
                                format!("skill-detail-{skill_id}-summary"),
                                &skill.summary,
                            ))
                            .into_any_element()
                    }),
            )
            .when(skill.match_mode == MatchMode::Lexical, |view| {
                view.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(cx.theme().muted_foreground)
                                .child(ui.text("匹配写法", "Formas de coincidencia")),
                        )
                        .child(if skill.patterns.is_empty() {
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child("—")
                                .into_any_element()
                        } else {
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_1p5()
                                .children(skill.patterns.iter().enumerate().map(
                                    |(idx, pattern)| {
                                        div()
                                            .px_2p5()
                                            .py_1()
                                            .rounded_full()
                                            .bg(cx.theme().accent)
                                            .text_xs()
                                            .text_color(cx.theme().foreground)
                                            .child(selectable_plain_text(
                                                format!("skill-detail-{skill_id}-pattern-{idx}"),
                                                pattern,
                                            ))
                                    },
                                ))
                                .into_any_element()
                        }),
                )
            })
            .when(
                skill.match_mode == MatchMode::Grammar
                    || skill.heuristic.status != HeuristicStatus::None,
                |view| view.child(self.learning_skill_heuristic_section(skill, cx)),
            )
            .when(!skill.anti_examples.is_empty(), |view| {
                view.child(list(
                    "anti-examples",
                    ui.text("反例", "Contraejemplos"),
                    &skill.anti_examples,
                ))
            })
            .child(
                div()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .pt_4()
                    .child(self.learning_skill_occurrences_section(skill, cx)),
            )
            .when(!skill.examples.is_empty(), |view| {
                view.child(list(
                    "examples",
                    ui.text("例句", "Ejemplos"),
                    &skill.examples,
                ))
            })
            .when(!skill.sources.is_empty(), |view| {
                view.child(list("sources", ui.text("来源", "Fuentes"), &skill.sources))
            })
            .into_any_element()
    }

    pub(super) fn learning_skill_rules_drawer(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let accent = design::skill_accent(cx);
        let muted = cx.theme().muted_foreground;
        let is_custom = self.learning_skills.constraints_custom;
        let heuristic_prompt_custom = self.learning_skills.heuristic_prompt_custom;
        let rules_chars = self
            .value(crate::InputKey::SkillPromptConstraints, cx)
            .trim()
            .chars()
            .count();
        let prompt_chars = self
            .value(crate::InputKey::SkillHeuristicPrompt, cx)
            .trim()
            .chars()
            .count();
        let exemplars = self.learning_skills.exemplars();
        let agy_selected = self.learning_skills.compiler_config.backend
            == heuristic::HeuristicCompilerBackend::AgyCli;
        let agy_model = self.learning_skills.compiler_config.agy_model.clone();
        let agy_available = self.learning_skills.agy_available;
        let mut compiler_controls = div()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(ui.text("编译引擎", "Motor de compilación")),
                    )
                    .child(
                        self.button(
                            "knowledge-heuristic-backend-default",
                            ui.text("默认 AI 模型", "IA predeterminada"),
                            Action::Skill(Command::SetHeuristicCompilerBackend(
                                heuristic::HeuristicCompilerBackend::DefaultAi,
                            )),
                            cx,
                        )
                        .selected(!agy_selected),
                    )
                    .child({
                        let button = self
                            .button(
                                "knowledge-heuristic-backend-agy",
                                ui.text("本机 agy CLI", "agy CLI local"),
                                Action::Skill(Command::SetHeuristicCompilerBackend(
                                    heuristic::HeuristicCompilerBackend::AgyCli,
                                )),
                                cx,
                            )
                            .selected(agy_selected)
                            .disabled(!agy_available && !agy_selected);
                        if agy_available {
                            button
                        } else {
                            button.tooltip(ui.text(
                                "未检测到本机 agy；请先安装并登录 agy（检查 PATH 与 ~/.local/bin/agy），再重新打开此面板。",
                                "agy local no detectado; instala e inicia sesión en agy (revisa PATH y ~/.local/bin/agy) y vuelve a abrir este panel.",
                            ))
                        }
                    }),
            );
        if !agy_available {
            compiler_controls =
                compiler_controls.child(div().text_xs().text_color(muted).child(ui.text(
                    "未检测到本机 agy（检查 PATH 与 ~/.local/bin/agy）",
                    "No se detectó agy local (revisa PATH y ~/.local/bin/agy)",
                )));
        }
        if agy_selected {
            let mut presets = div().flex().items_center().gap_1p5().flex_wrap();
            for (index, (model, label)) in heuristic::AGY_MODEL_PRESETS.iter().enumerate() {
                let label = if model.is_empty() {
                    ui.text("跟随 agy 默认", "Predeterminado de agy")
                } else {
                    *label
                };
                presets = presets.child(
                    self.button(
                        format!("knowledge-heuristic-agy-model-{index}"),
                        label,
                        Action::Skill(Command::SetHeuristicAgyModel((*model).to_string())),
                        cx,
                    )
                    .selected(agy_model.as_str() == *model),
                );
            }
            compiler_controls = compiler_controls
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(ui.text("agy 模型", "Modelo de agy")),
                        )
                        .child(presets),
                )
                .child(
                    div().text_xs().text_color(muted).child(ui.text(
                        "仅用于后台编译 QuickJS 语法匹配脚本；在空临时目录运行，不影响学习助手日常问答。",
                        "Solo se usa para compilar scripts QuickJS en segundo plano; se ejecuta en un directorio temporal vacío y no afecta al asistente de estudio.",
                    )),
                );
        }
        let owner = cx.entity().downgrade();
        let candidates = self
            .learning_skills
            .book
            .skills()
            .iter()
            .filter(|skill| !self.learning_skills.is_exemplar(&skill.id))
            .map(|skill| (skill.id.clone(), skill.title.clone()))
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_sm().font_semibold().child(if is_custom {
                ui.text("自定义生成规则", "Reglas personalizadas")
            } else {
                ui.text("默认生成规则", "Reglas predeterminadas")
            }))
            .child(div().text_xs().text_color(muted).child(ui.text(
                "提炼和优化 Skill 时都会参考这里的规则与范例。",
                "La extracción y la optimización usan estas reglas y ejemplos.",
            )))
            .child(self.inputs.render(crate::InputKey::SkillPromptConstraints))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                self.button(
                                    "knowledge-rules-save",
                                    ui.text("保存规则", "Guardar reglas"),
                                    Action::SaveSkillPromptConstraints,
                                    cx,
                                )
                                .primary()
                                .small(),
                            )
                            .child(
                                self.button(
                                    "knowledge-rules-reset",
                                    ui.text("恢复默认", "Restablecer"),
                                    Action::ResetSkillPromptConstraints,
                                    cx,
                                )
                                .small(),
                            ),
                    )
                    .child(div().text_xs().text_color(muted).child(match ui {
                        UiLang::Zh => format!(
                            "{rules_chars} / {} 字符 · 与「设置 → Skill 生成规则」实时同步",
                            learning_skill_extract::MAX_CONSTRAINTS_CHARS
                        ),
                        UiLang::Es => format!(
                            "{rules_chars} / {} caracteres · Sincronizado con Ajustes",
                            learning_skill_extract::MAX_CONSTRAINTS_CHARS
                        ),
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .pt_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .flex_wrap()
                            .child(div().text_sm().font_semibold().child(ui.text(
                                "本地规则编译 Prompt（QuickJS）",
                                "Prompt de compilación local (QuickJS)",
                            )))
                            .child(div().text_xs().text_color(muted).child(
                                if heuristic_prompt_custom {
                                    ui.text("自定义", "Personalizado")
                                } else {
                                    ui.text("默认", "Predeterminado")
                                },
                            )),
                    )
                    .child(div().text_xs().text_color(muted).child(ui.text(
                        "编译本地规则时发给 AI 的系统提示词；保存后下次编译立即生效。",
                        "Instrucciones de sistema para compilar reglas locales; se aplican en la próxima compilación.",
                    )))
                    .child(compiler_controls)
                    .child(self.inputs.render(crate::InputKey::SkillHeuristicPrompt))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .flex_wrap()
                                    .child(
                                        self.button(
                                            "knowledge-heuristic-prompt-save",
                                            ui.text("保存 Prompt", "Guardar prompt"),
                                            Action::Skill(Command::SaveHeuristicPrompt),
                                            cx,
                                        )
                                        .primary()
                                        .small(),
                                    )
                                    .child(
                                        self.button(
                                            "knowledge-heuristic-prompt-reset",
                                            ui.text("恢复默认", "Restablecer"),
                                            Action::Skill(Command::ResetHeuristicPrompt),
                                            cx,
                                        )
                                        .small(),
                                    ),
                            )
                            .child(div().text_xs().text_color(muted).child(match ui {
                                UiLang::Zh => format!(
                                    "{prompt_chars} / {} 字符 · 留空保存等同恢复默认",
                                    heuristic::MAX_SYSTEM_PROMPT_CHARS
                                ),
                                UiLang::Es => format!(
                                    "{prompt_chars} / {} caracteres · Guardar vacío restaura el valor predeterminado",
                                    heuristic::MAX_SYSTEM_PROMPT_CHARS
                                ),
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .pt_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap_2()
                            .child(div().text_sm().font_semibold().child(format!(
                                "{} {} / {}",
                                ui.text("风格范例", "Ejemplos de estilo"),
                                exemplars.len(),
                                learning_skill_extract::MAX_EXEMPLARS
                            )))
                            .child(
                                Button::new("knowledge-exemplar-picker")
                                    .label(ui.text("＋ 选择范例", "＋ Elegir ejemplo"))
                                    .small()
                                    .disabled(
                                        candidates.is_empty()
                                            || exemplars.len()
                                                >= learning_skill_extract::MAX_EXEMPLARS,
                                    )
                                    .dropdown_menu_with_anchor(
                                        Anchor::BottomRight,
                                        move |menu, _, _| {
                                            candidates.iter().fold(menu, |menu, (id, title)| {
                                                menu.item(card_menu_action_item(
                                                    owner.clone(),
                                                    title.clone(),
                                                    Action::Skill(Command::AddExemplar(id.clone())),
                                                    false,
                                                ))
                                            })
                                        },
                                    ),
                            ),
                    )
                    .child(if exemplars.is_empty() {
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(ui.text(
                                "选择你满意的 Skill 作为写作参考。",
                                "Elige las Skills que quieras usar como referencia.",
                            ))
                            .into_any_element()
                    } else {
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .children(exemplars.iter().map(|ex| {
                                let id = ex.id.clone();
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .pl_2()
                                    .pr_1()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(accent.opacity(0.12))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(accent)
                                            .child(format!("★ {}", ex.title)),
                                    )
                                    .child(
                                        self.button(
                                            format!("knowledge-exemplar-remove-{id}"),
                                            "×",
                                            Action::Skill(
                                                crate::domains::skills::Command::RemoveExemplar(id),
                                            ),
                                            cx,
                                        )
                                        .ghost()
                                        .xsmall(),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }

    fn learning_skill_optimization_card(
        &self,
        old: &Skill,
        proposed: &Skill,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let accent = design::skill_accent(cx);
        let muted = cx.theme().muted_foreground;
        let field = |title: &str, old_value: String, new_value: String| {
            let changed = old_value.trim() != new_value.trim();
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(if changed {
                    accent.opacity(0.45)
                } else {
                    cx.theme().border
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(muted)
                                .child(title.to_string()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(if changed { accent } else { muted })
                                .child(if changed {
                                    ui.text("有变化", "Cambió")
                                } else {
                                    ui.text("未变化", "Sin cambios")
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(ui.text("旧版", "Anterior")),
                                )
                                .child(
                                    div().text_sm().whitespace_normal().text_color(muted).child(
                                        if old_value.is_empty() {
                                            "—".to_string()
                                        } else {
                                            old_value
                                        },
                                    ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(ui.text("新版", "Nueva")),
                                )
                                .child(div().text_sm().whitespace_normal().child(
                                    if new_value.is_empty() {
                                        "—".to_string()
                                    } else {
                                        new_value
                                    },
                                )),
                        ),
                )
        };
        let list_text = |values: &[String]| {
            if values.is_empty() {
                "—".to_string()
            } else {
                values.join("\n")
            }
        };
        let opt = &self.learning_skills.optimization;
        let rules_label = if opt.using_custom_rules {
            ui.text("自定义规则", "reglas personalizadas")
        } else {
            ui.text("默认规则", "reglas predeterminadas")
        };
        let exemplar_summary = if opt.exemplar_titles.is_empty() {
            ui.text("0 条范例", "0 ejemplos").to_string()
        } else {
            match ui {
                UiLang::Zh => format!(
                    "{} 条范例（{}）",
                    opt.exemplar_titles.len(),
                    opt.exemplar_titles.join("、")
                ),
                UiLang::Es => format!(
                    "{} ejemplos ({})",
                    opt.exemplar_titles.len(),
                    opt.exemplar_titles.join(", ")
                ),
            }
        };
        let basis_line = match ui {
            UiLang::Zh => format!(
                "优化依据：{rules_label} · {exemplar_summary} · 参考 {} 条本地命中原句",
                opt.sample_count
            ),
            UiLang::Es => format!(
                "Base: {rules_label} · {exemplar_summary} · {} frases reales",
                opt.sample_count
            ),
        };
        let feedback_used = opt.feedback_used.clone();
        panel(cx)
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .child(ui.text("优化对比", "Comparación de optimización")),
                    )
                    .child(div().text_xs().text_color(muted).child(ui.text(
                        "确认前不会覆盖原 Skill",
                        "No se sobrescribe hasta confirmar",
                    ))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(cx.theme().muted)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_xs()
                                    .whitespace_normal()
                                    .text_color(muted)
                                    .child(basis_line),
                            )
                            .when(!feedback_used.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_xs()
                                        .whitespace_normal()
                                        .text_color(accent)
                                        .child(match ui {
                                            UiLang::Zh => format!("本次定向意见：{feedback_used}"),
                                            UiLang::Es => {
                                                format!("Indicación aplicada: {feedback_used}")
                                            }
                                        }),
                                )
                            }),
                    )
                    .child(
                        self.button(
                            "skill-optimize-open-rules",
                            ui.text("查看 / 修改规则", "Ver / editar reglas"),
                            Action::Skill(crate::domains::skills::Command::ToggleKnowledgeRules),
                            cx,
                        )
                        .ghost()
                        .small(),
                    ),
            )
            .child(field(
                ui.text("匹配模式", "Modo"),
                match_mode_label(old.match_mode, ui).into(),
                match_mode_label(proposed.match_mode, ui).into(),
            ))
            .child(field(
                ui.text("预筛", "Prefiltro"),
                prefilter_label(old.prefilter, ui).into(),
                prefilter_label(proposed.prefilter, ui).into(),
            ))
            .child(field(
                ui.text("反例", "Contraejemplos"),
                list_text(&old.anti_examples),
                list_text(&proposed.anti_examples),
            ))
            .child(field(
                ui.text("标题", "Título"),
                old.title.clone(),
                proposed.title.clone(),
            ))
            .child(field(
                ui.text("用法", "Uso"),
                old.summary.clone(),
                proposed.summary.clone(),
            ))
            .child(field(
                ui.text("例句", "Ejemplos"),
                list_text(&old.examples),
                list_text(&proposed.examples),
            ))
            .child(field(
                ui.text("匹配写法", "Formas de coincidencia"),
                list_text(&old.patterns),
                list_text(&proposed.patterns),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .pt_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.))
                            .child(Input::new(&self.inputs[InputKey::SkillRewriteFeedback])),
                    )
                    .child(
                        self.button(
                            "skill-optimize-with-feedback",
                            ui.text("按意见重优化", "Reoptimizar con indicación"),
                            Action::Skill(
                                crate::domains::skills::Command::OptimizeSelectedWithFeedback,
                            ),
                            cx,
                        )
                        .outline()
                        .small(),
                    )
                    .child(
                        self.button(
                            "skill-optimize-promote-rule",
                            ui.text("记入默认规则", "Guardar en reglas"),
                            Action::Skill(
                                crate::domains::skills::Command::PromoteOptimizeFeedbackToRule,
                            ),
                            cx,
                        )
                        .ghost()
                        .small(),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        self.button(
                            "skill-optimize-accept",
                            ui.text("采纳优化", "Aplicar optimización"),
                            Action::Skill(crate::domains::skills::Command::AcceptOptimization),
                            cx,
                        )
                        .primary(),
                    )
                    .child(self.button(
                        "skill-optimize-edit",
                        ui.text("编辑后保存", "Editar y guardar"),
                        Action::Skill(crate::domains::skills::Command::EditOptimization),
                        cx,
                    ))
                    .child(self.button(
                        "skill-optimize-discard",
                        ui.text("放弃", "Descartar"),
                        Action::Skill(crate::domains::skills::Command::DiscardOptimization),
                        cx,
                    )),
            )
            .into_any_element()
    }

    fn learning_skill_heuristic_section(&self, skill: &Skill, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let state = &self.learning_skills;
        let compiling = state
            .heuristic_job
            .as_ref()
            .is_some_and(|job| job.skill_id == skill.id);
        let h = &skill.heuristic;
        let muted = cx.theme().muted_foreground;
        let (status_dot, status_color, status_label) = if compiling {
            (
                "◌",
                cx.theme().primary,
                ui.text("正在编译本地规则（QuickJS）…", "Compilando regla local…")
                    .to_string(),
            )
        } else {
            match h.status {
                HeuristicStatus::Ready => {
                    let summary = if h.eval_summary.is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", h.eval_summary)
                    };
                    (
                        "●",
                        cx.theme().primary,
                        format!(
                            "{}{}",
                            ui.text("本地规则已就绪（0 token 离线匹配）", "Regla local lista"),
                            summary
                        ),
                    )
                }
                HeuristicStatus::LlmFallback => (
                    "○",
                    muted,
                    ui.text(
                        "本地规则未达标 · 当前使用 AI 复核模式",
                        "Usando verificación con IA",
                    )
                    .to_string(),
                ),
                HeuristicStatus::Disabled => (
                    "○",
                    muted,
                    ui.text("本地规则已停用", "Regla local desactivada")
                        .to_string(),
                ),
                HeuristicStatus::None => (
                    "○",
                    muted,
                    ui.text(
                        "尚未生成本地规则 · 当前使用 AI 复核模式",
                        "Sin regla local · usando IA",
                    )
                    .to_string(),
                ),
            }
        };
        let can_compile = !state.editing && !skill.examples.is_empty();
        let can_toggle = matches!(h.status, HeuristicStatus::Ready | HeuristicStatus::Disabled);
        let can_view = h.status != HeuristicStatus::None
            && (!h.script.is_empty() || !h.eval_summary.is_empty());
        let mut actions = div().flex().items_center().gap_2().flex_wrap();
        if can_compile {
            let label = if h.status == HeuristicStatus::None {
                ui.text("生成本地匹配", "Generar coincidencia")
            } else {
                ui.text("重新生成匹配", "Regenerar coincidencia")
            };
            let btn = self
                .button(
                    format!("skill-heuristic-recompile-{}", skill.id),
                    label,
                    Action::Skill(Command::RecompileHeuristic),
                    cx,
                )
                .small()
                .disabled(compiling);
            let btn = if h.status == HeuristicStatus::None {
                btn.primary()
            } else {
                btn.outline()
            };
            actions = actions.child(btn);
        }
        if can_view {
            actions = actions.child(
                self.button(
                    format!("skill-heuristic-script-{}", skill.id),
                    if state.heuristic_script_open {
                        ui.text("收起脚本", "Ocultar script")
                    } else {
                        ui.text("查看脚本", "Ver script")
                    },
                    Action::Skill(Command::ToggleHeuristicScript),
                    cx,
                )
                .small()
                .outline(),
            );
        }
        if can_toggle {
            actions = actions.child(
                self.button(
                    format!("skill-heuristic-toggle-enabled-{}", skill.id),
                    if h.status == HeuristicStatus::Ready {
                        ui.text("停用", "Desactivar")
                    } else {
                        ui.text("启用", "Activar")
                    },
                    Action::Skill(Command::ToggleHeuristicEnabled),
                    cx,
                )
                .small()
                .outline()
                .disabled(compiling),
            );
        }
        let header_row = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .flex_wrap()
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_1p5()
                    .flex_1()
                    .min_w(px(220.))
                    .text_xs()
                    .text_color(status_color)
                    .child(status_dot)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .child(status_label),
                    ),
            )
            .when(can_compile || can_toggle || can_view, |row| {
                row.child(actions)
            });
        let mut section = div()
            .w_full()
            .min_w_0()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().muted.opacity(0.35))
            .flex()
            .flex_col()
            .gap_2p5()
            .child(header_row);
        if state.heuristic_script_open && can_view {
            if !h.eval_summary.is_empty() {
                section = section.child(div().text_xs().text_color(muted).child(
                    selectable_plain_text(
                        format!("skill-heuristic-summary-{}", skill.id),
                        &h.eval_summary,
                    ),
                ));
            }
            if !h.script.is_empty() {
                section = section.child(div().p_2().rounded_md().bg(cx.theme().muted).child(
                    selectable_plain_text(
                        format!("skill-heuristic-script-text-{}", skill.id),
                        &h.script,
                    ),
                ));
            }
        }
        section.into_any_element()
    }

    fn learning_skill_occurrences_section(&self, skill: &Skill, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let state = &self.learning_skills;
        let grammar_mode = skill.match_mode == MatchMode::Grammar;
        let local_ready = skill.heuristic.status == HeuristicStatus::Ready
            && !skill.heuristic.script.trim().is_empty();
        let patterns_empty = !grammar_mode && skill.patterns.is_empty();
        let kinds = state.detail_occurrence_kinds();
        let mut header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .flex_wrap()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text("我的资料", "Mis materiales")),
                    )
                    .when(!patterns_empty, |row| {
                        let count = state.detail_count_text(ui);
                        row.when(!count.is_empty(), |row| {
                            row.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(count),
                            )
                        })
                    }),
            );
        if !patterns_empty && kinds.len() >= 2 {
            let mut filters = div().flex().items_center().gap_1().flex_wrap().child(
                self.button(
                    "skill-occ-filter-all",
                    ui.text("全部", "Todas"),
                    Action::Skill(crate::domains::skills::Command::OccurrenceFilter(
                        "all".into(),
                    )),
                    cx,
                )
                .ghost()
                .selected(state.detail.kind_filter.is_none()),
            );
            for kind in kinds {
                filters = filters.child(
                    self.button(
                        format!("skill-occ-filter-{}", kind.tag()),
                        occurrence_kind_label(kind, ui),
                        Action::Skill(crate::domains::skills::Command::OccurrenceFilter(
                            kind.tag().into(),
                        )),
                        cx,
                    )
                    .ghost()
                    .selected(state.detail.kind_filter == Some(kind)),
                );
            }
            header = header.child(filters);
        }
        let mut section = div().flex().flex_col().gap_2().child(header);
        if grammar_mode && !local_ready {
            if let Some(preview) = &state.detail.grammar_preview {
                section = section.child(div().text_xs().child(match ui {
                    UiLang::Zh => format!(
                        "预筛 {} 句候选 · 已缓存 {} 句 · 待 AI 识别 {} 句",
                        preview.total_candidates,
                        preview.cached_checked,
                        preview.uncached_candidates
                    ),
                    UiLang::Es => format!(
                        "{} candidatas · {} verificadas · {} pendientes de IA",
                        preview.total_candidates,
                        preview.cached_checked,
                        preview.uncached_candidates
                    ),
                }));
            }
            if let Some(job) = &state.detail.grammar_job {
                if job.verifying {
                    let progress = state
                        .detail
                        .grammar_progress
                        .map(|p| format!("{}/{}", p.checked, p.total))
                        .unwrap_or_default();
                    section = section.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_xs().child(format!(
                                "{} {progress}",
                                ui.text("AI 识别中…", "Verificando con IA…")
                            )))
                            .child(
                                self.button(
                                    "skill-grammar-cancel",
                                    ui.text("取消", "Cancelar"),
                                    Action::Skill(Command::CancelGrammar),
                                    cx,
                                )
                                .disabled(job.cancel.load(Ordering::SeqCst)),
                            ),
                    );
                }
            } else {
                section = section.child(
                    self.button(
                        "skill-grammar-verify",
                        ui.text("AI 识别语法例句", "Verificar ejemplos gramaticales con IA"),
                        Action::Skill(Command::VerifyGrammar),
                        cx,
                    )
                    .disabled(
                        state
                            .detail
                            .grammar_preview
                            .as_ref()
                            .is_some_and(|p| p.uncached_candidates == 0),
                    ),
                );
            }
        }

        if patterns_empty {
            return section
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(ui.text(
                            "未填写匹配写法，暂不扫描材料",
                            "Sin formas de coincidencia; aún no se escanean los materiales",
                        )),
                )
                .into_any_element();
        }
        if state.detail.scanning && state.detail.result.is_none() {
            return section
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(ui.text("正在扫描本地资料…", "Escaneando materiales locales…")),
                )
                .into_any_element();
        }
        if !state.detail.error.is_empty() {
            section = section.child(div().text_sm().text_color(cx.theme().danger).child(format!(
                "{}: {}",
                ui.text("扫描失败", "Error de escaneo"),
                state.detail.error
            )));
            if !grammar_mode || state.detail.result.is_none() {
                return section.into_any_element();
            }
        }
        let Some(result) = &state.detail.result else {
            return section
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(ui.text("正在扫描本地资料…", "Escaneando materiales locales…")),
                )
                .into_any_element();
        };
        if result.total_hits == 0 {
            return section
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(if local_ready {
                            ui.text(
                                "本地规则暂未在资料中命中",
                                "La regla local aún no coincide en tus materiales",
                            )
                        } else if grammar_mode {
                            ui.text(
                                "暂无已验证语法例句",
                                "Aún no hay ejemplos gramaticales verificados",
                            )
                        } else {
                            ui.text(
                        "当前写法暂未在本地资料中命中，可补充常见变形写法",
                        "Sin coincidencias locales por ahora; puedes añadir variantes frecuentes",
                    )
                        }),
                )
                .into_any_element();
        }
        let filtered_count = state.detail_filtered_indices().len();
        let visible = state.detail_visible_indices();
        let mut list = div().flex().flex_col().gap_2();
        for index in visible {
            if let Some(occurrence) = result.occurrences.get(index) {
                list = list.child(self.learning_skill_occurrence_row(index, occurrence, cx));
            }
        }
        section = section.child(list);
        if filtered_count > OCCURRENCE_PREVIEW_LIMIT {
            let remaining = filtered_count - OCCURRENCE_PREVIEW_LIMIT;
            let label = if state.detail.expanded {
                ui.text("收起", "Contraer").to_string()
            } else if ui == UiLang::Zh {
                format!("展开其余 {remaining} 处")
            } else {
                format!("Mostrar otras {remaining}")
            };
            section = section.child(
                self.button(
                    "skill-occ-toggle-expand",
                    label,
                    Action::Skill(crate::domains::skills::Command::OccurrencesToggleExpand),
                    cx,
                )
                .ghost(),
            );
        }
        section.into_any_element()
    }

    fn learning_skill_occurrence_row(
        &self,
        index: usize,
        occurrence: &occurrences::SkillOccurrence,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let accent = design::skill_accent(cx);
        let kind_label = occurrence_kind_label(occurrence.kind, ui);
        let mut meta = div().flex().items_center().gap_1p5().min_w_0().child(
            div()
                .flex_none()
                .px_1p5()
                .py_0p5()
                .rounded_full()
                .bg(accent.opacity(0.14))
                .text_xs()
                .text_color(accent)
                .child(kind_label),
        );
        if !occurrence.material_label.trim().is_empty() {
            meta = meta.child(
                div()
                    .min_w_0()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("· {}", occurrence.material_label)),
            );
        }
        if !occurrence.location_label.trim().is_empty() {
            meta = meta.child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("· {}", occurrence.location_label)),
            );
        }
        let body =
            highlighted_occurrence_text(&occurrence.text, &occurrence.matched_ranges, accent, true);
        let mut actions = div().flex().flex_none().items_center().gap_1();
        if occurrence.audition.is_some() && occurrence.media_available {
            let active = self.learning_skills.audition_active(index);
            actions = actions.child(
                self.button(
                    format!("skill-occ-audition-{index}"),
                    if active {
                        ui.text("■ 停止", "■ Parar")
                    } else {
                        ui.text("▶ 试听", "▶ Escuchar")
                    },
                    Action::Skill(crate::domains::skills::Command::OccurrenceAudition(index)),
                    cx,
                )
                .ghost(),
            );
        }
        actions = actions.child(
            self.button(
                format!("skill-occ-locate-{index}"),
                ui.text("定位 ›", "Ir ›"),
                Action::Skill(crate::domains::skills::Command::OccurrenceLocate(index)),
                cx,
            )
            .ghost(),
        );
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .child(meta)
            .when(!occurrence.reason.is_empty(), |row| {
                row.child(
                    div()
                        .text_xs()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(cx.theme().accent)
                        .text_color(cx.theme().muted_foreground)
                        .child(occurrence.reason.clone()),
                )
            })
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .child(div().flex_1().min_w_0().text_sm().child(body))
                    .child(actions),
            )
            .into_any_element()
    }

    pub(super) fn learning_skill_editor(
        &self,
        _window: &mut Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let grammar_mode = self.learning_skills.draft_mode == MatchMode::Grammar;
        let patterns_empty = self.value(InputKey::SkillPatterns, cx).trim().is_empty();
        let draft_busy = self.learning_skills.draft_busy();
        let draft_has_hits = self
            .learning_skills
            .draft
            .result
            .as_ref()
            .is_some_and(|result| result.total_hits > 0);
        let mut draft_panel = div().flex().flex_col().gap_2().child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(self.learning_skills.draft_status_text(ui)),
                )
                .when(draft_has_hits && !draft_busy, |row| {
                    row.child(
                        self.button(
                            "skill-draft-preview",
                            if self.learning_skills.draft.expanded {
                                ui.text("收起 ▴", "Contraer ▴")
                            } else {
                                ui.text("预览 ▾", "Vista ▾")
                            },
                            Action::Skill(crate::domains::skills::Command::DraftPreviewToggle),
                            cx,
                        )
                        .ghost(),
                    )
                }),
        );
        if draft_has_hits && !draft_busy {
            let samples = self.learning_skills.draft_sample_indices();
            if !samples.is_empty()
                && let Some(result) = &self.learning_skills.draft.result
            {
                let accent = design::skill_accent(cx);
                let mut list = div().flex().flex_col().gap_1();
                for index in samples {
                    let Some(occurrence) = result.occurrences.get(index) else {
                        continue;
                    };
                    let material = if occurrence.material_label.trim().is_empty() {
                        occurrence_kind_label(occurrence.kind, ui).to_string()
                    } else {
                        format!(
                            "{} · {}",
                            occurrence_kind_label(occurrence.kind, ui),
                            occurrence.material_label
                        )
                    };
                    list = list.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .p_2()
                            .rounded_md()
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(material),
                            )
                            .child(div().text_sm().child(highlighted_occurrence_text(
                                &occurrence.text,
                                &occurrence.matched_ranges,
                                accent,
                                false,
                            ))),
                    );
                }
                draft_panel = draft_panel.child(list);
            }
        }
        let mode_controls = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(
                self.button(
                    "skill-mode-lexical",
                    match_mode_label(MatchMode::Lexical, ui),
                    Action::Skill(Command::SetMatchMode(MatchMode::Lexical)),
                    cx,
                )
                .selected(!grammar_mode),
            )
            .child(
                self.button(
                    "skill-mode-grammar",
                    match_mode_label(MatchMode::Grammar, ui),
                    Action::Skill(Command::SetMatchMode(MatchMode::Grammar)),
                    cx,
                )
                .selected(grammar_mode),
            );
        let mut prefilter_controls = div().flex().flex_wrap().gap_2();
        if grammar_mode {
            for prefilter in [
                GrammarPrefilter::EnPresentParticiple,
                GrammarPrefilter::EnPastParticiple,
                GrammarPrefilter::EnClause,
                GrammarPrefilter::Any,
            ] {
                let label = prefilter_label(prefilter, ui);
                prefilter_controls = prefilter_controls.child(
                    self.button(
                        format!("skill-prefilter-{}", prefilter.tag()),
                        label,
                        Action::Skill(Command::SetGrammarPrefilter(prefilter)),
                        cx,
                    )
                    .selected(self.learning_skills.draft_prefilter == prefilter),
                );
            }
        }
        panel(cx)
            .gap_3()
            .child(div().text_xl().font_semibold().child(
                if self.learning_skills.draft_id.is_empty() {
                    ui.text("新建 Skill", "Nueva Skill")
                } else {
                    ui.text("编辑 Skill", "Editar Skill")
                },
            ))
            .child(mode_controls)
            .when(grammar_mode, |editor| editor.child(prefilter_controls))
            .when(grammar_mode || !self.value(InputKey::SkillAntiExamples, cx).trim().is_empty(), |editor| {
                editor.child(self.field(
                    InputKey::SkillAntiExamples,
                    ui.text("反例（排除易混句型）", "Contraejemplos (estructuras confundibles)"),
                ))
            })
            .child(self.field(InputKey::SkillTitle, ui.text("标题", "Título")))
            .child(self.field(
                InputKey::SkillBody,
                ui.text("用法", "Uso"),
            ))
            .child(self.field(
                InputKey::SkillExamples,
                ui.text("例句（0–5 条，每行一条）", "Ejemplos (0–5, uno por línea)"),
            ))
            .when(!grammar_mode, |editor| editor.child(self.field(
                InputKey::SkillPatterns,
                ui.text(
                    "匹配写法，每行一条（仅这些参与标记）",
                    "Formas de coincidencia, una por línea (solo estas se marcan)",
                ),
            )))
            .when(!grammar_mode && patterns_empty, |editor| {
                editor.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(ui.text(
                            "未填写匹配写法，保存后不会在学习材料中自动提示",
                            "Sin formas de coincidencia; no se avisará automáticamente en los materiales de estudio",
                        )),
                )
            })
            .when(!grammar_mode && !patterns_empty, |editor| editor.child(draft_panel))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        self.button(
                            "skill-save",
                            ui.text("保存", "Guardar"),
                            Action::Skill(crate::domains::skills::Command::Save),
                            cx,
                        )
                        .primary(),
                    )
                    .child(self.button(
                        "skill-cancel",
                        ui.text("取消", "Cancelar"),
                        Action::Skill(crate::domains::skills::Command::CancelEdit),
                        cx,
                    )),
            )
            .into_any_element()
    }
}

fn sample_occurrences_for_optimize(skill: &Skill, detail: &DetailOccurrences) -> Vec<String> {
    let mut samples = Vec::new();
    if detail.key == detail_occurrence_key(skill)
        && let Some(result) = &detail.result
    {
        for occurrence in &result.occurrences {
            let text = occurrence.text.trim();
            if !text.is_empty() && !samples.iter().any(|sample: &String| sample == text) {
                samples.push(text.to_string());
                if samples.len() >= 5 {
                    break;
                }
            }
        }
    }
    samples
}

fn occurrence_kind_label(kind: OccurrenceKind, ui: UiLang) -> &'static str {
    match (kind, ui) {
        (OccurrenceKind::Audio, UiLang::Zh) => "音频",
        (OccurrenceKind::Audio, UiLang::Es) => "Audio",
        (OccurrenceKind::Video, UiLang::Zh) => "视频",
        (OccurrenceKind::Video, UiLang::Es) => "Vídeo",
        (OccurrenceKind::Card, UiLang::Zh) => "闪卡",
        (OccurrenceKind::Card, UiLang::Es) => "Tarjetas",
        (OccurrenceKind::Annotation, UiLang::Zh) => "批注",
        (OccurrenceKind::Annotation, UiLang::Es) => "Anotaciones",
    }
}

pub(super) fn highlighted_occurrence_text(
    text: &str,
    ranges: &[std::ops::Range<usize>],
    accent: Hsla,
    highlight_background: bool,
) -> AnyElement {
    let mut valid = ranges
        .iter()
        .filter(|range| {
            range.start < range.end
                && range.end <= text.len()
                && text.is_char_boundary(range.start)
                && text.is_char_boundary(range.end)
        })
        .cloned()
        .collect::<Vec<_>>();
    valid.sort_by(|a, b| a.start.cmp(&b.start).then(a.end.cmp(&b.end)));
    let mut merged: Vec<std::ops::Range<usize>> = Vec::with_capacity(valid.len());
    for range in valid {
        if let Some(last) = merged.last_mut()
            && range.start <= last.end
        {
            last.end = last.end.max(range.end);
            continue;
        }
        merged.push(range);
    }
    let highlights = merged
        .into_iter()
        .map(|range| {
            (
                range,
                HighlightStyle {
                    color: Some(accent),
                    background_color: highlight_background.then_some(accent.opacity(0.14)),
                    underline: Some(UnderlineStyle {
                        thickness: px(2.),
                        color: Some(accent),
                        wavy: false,
                    }),
                    ..Default::default()
                },
            )
        })
        .collect::<Vec<_>>();
    if highlights.is_empty() {
        StyledText::new(text.to_string()).into_any_element()
    } else {
        StyledText::new(text.to_string())
            .with_highlights(highlights)
            .into_any_element()
    }
}
