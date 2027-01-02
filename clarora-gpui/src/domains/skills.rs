//! Learning Skill commands. The library page owns cached state; commands only
//! update it after explicit user input.
use super::shell::navigate;
use super::*;

#[derive(Clone)]
pub(crate) enum Command {
    New,
    NewPrefilled(crate::writing_ui::SkillPrefill),
    Select(String),
    Edit,
    CancelEdit,
    Save,
    ToggleEnabled,
    DeletePrompt,
    DeleteConfirm,
    OpenMarkdown,
    Open(String),
    Filter(String),
    SelectAnnotation(String),
    LocateAnnotation(String),
    SelectNote(String),
    LocateNote(String),
    StartMaterials,
    ExtractSelection(String),
    StartChat(usize),
    SourceKindFilter(Option<String>),
    SourceCategory(String),
    SourceClearSelected,
    SourceToggleUnextracted(bool),
    ConfirmSources,
    PreviewSelect(usize),
    PreviewTarget(String),
    PreviewEdit,
    ConfirmGeneration,
    ConfirmAllGeneration,
    CloseGeneration,
    CancelBackground,
    DismissBackground,
    OpenDraftPreview,
    ToggleEnabledById(String),
    SetMatchMode(clarora_gpui::learning_skills::MatchMode),
    SetGrammarPrefilter(clarora_gpui::learning_skills::GrammarPrefilter),
    VerifyGrammar,
    CancelGrammar,
    RecompileHeuristic,
    ToggleHeuristicEnabled,
    ToggleHeuristicScript,
    MarkAntiExample(String, String),
    OccurrencesToggleExpand,
    OccurrenceFilter(String),
    DraftPreviewToggle,
    OccurrenceAudition(usize),
    OccurrenceLocate(usize),
    ToggleExemplar,
    AddExemplar(String),
    RemoveExemplar(String),
    ToggleKnowledgeRules,
    SaveHeuristicPrompt,
    ResetHeuristicPrompt,
    SetHeuristicCompilerBackend(clarora_gpui::learning_skill_heuristic::HeuristicCompilerBackend),
    SetHeuristicAgyModel(String),
    OptimizeSelected,
    OptimizeSelectedWithFeedback,
    PromoteOptimizeFeedbackToRule,
    AcceptOptimization,
    EditOptimization,
    DiscardOptimization,
    ToggleGenerationRules,
    RegenerateDrafts,
    RewriteDraft,
    PromoteFeedbackToRule,
}

impl Command {
    pub(super) fn effects(&self, _app: &AppView) -> Effects {
        Effects::default()
    }

    pub(super) fn execute(
        self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        match self {
            Command::New => app.learning_skill_new(window, cx),
            Command::NewPrefilled(prefill) => {
                navigate(app, "skills".into(), true, window, cx)?;
                app.learning_skill_new_prefilled(prefill, window, cx);
            }
            Command::Select(id) => app.learning_skill_select(&id, window, cx),
            Command::Edit => app.learning_skill_edit(window, cx),
            Command::CancelEdit => app.learning_skill_cancel_edit(cx),
            Command::Save => app.learning_skill_save(window, cx)?,
            Command::ToggleEnabled => app.learning_skill_toggle_enabled(cx)?,
            Command::DeletePrompt => app.learning_skill_delete_prompt(cx),
            Command::DeleteConfirm => app.learning_skill_delete(cx)?,
            Command::OpenMarkdown => app.learning_skill_open_markdown(cx)?,
            Command::Open(id) => {
                navigate(app, "skills".into(), true, window, cx)?;
                app.learning_skill_select(&id, window, cx);
            }
            Command::Filter(tag) => app.knowledge_set_filter(&tag, window, cx),
            Command::SelectAnnotation(id) => app.knowledge_select_annotation(&id, cx),
            Command::LocateAnnotation(id) => app.knowledge_locate_annotation(&id, window, cx)?,
            Command::SelectNote(id) => app.knowledge_select_note(&id, cx),
            Command::LocateNote(id) => app.knowledge_locate_note(&id, window, cx)?,
            Command::StartMaterials => app.learning_skill_generation_start_materials(cx),
            Command::ExtractSelection(text) => {
                app.assistant.offer = None;
                app.extract_selected_text(text, cx)?;
            }
            Command::StartChat(index) => app.learning_skill_generation_start_chat(index, cx)?,
            Command::SourceKindFilter(tag) => {
                app.learning_skill_generation_set_kind_filter(tag.as_deref(), cx)
            }
            Command::SourceCategory(tag) => app.learning_skill_generation_select_category(&tag, cx),
            Command::SourceClearSelected => app.learning_skill_generation_clear_selected(cx),
            Command::SourceToggleUnextracted(only) => {
                app.learning_skill_generation_set_only_unextracted(only, cx)
            }
            Command::ConfirmSources => app.learning_skill_generation_confirm_sources(cx)?,
            Command::PreviewSelect(index) => app.learning_skill_generation_select_draft(index, cx),
            Command::PreviewTarget(id) => {
                app.learning_skill_generation_select_target((!id.is_empty()).then_some(id), cx)
            }
            Command::PreviewEdit => app.learning_skill_generation_edit(window, cx)?,
            Command::ConfirmGeneration => app.learning_skill_generation_confirm(window, cx)?,
            Command::ConfirmAllGeneration => {
                app.learning_skill_generation_confirm_all(window, cx)?
            }
            Command::CloseGeneration => app.learning_skill_generation_close(cx),
            Command::CancelBackground => app.learning_skill_generation_cancel_background(cx),
            Command::DismissBackground => app.learning_skill_generation_dismiss_background(cx),
            Command::OpenDraftPreview => app.learning_skill_generation_open_pending(cx),
            Command::ToggleEnabledById(id) => app.learning_skill_toggle_enabled_by_id(&id, cx)?,
            Command::SetMatchMode(mode) => app.learning_skill_set_match_mode(mode, cx),
            Command::SetGrammarPrefilter(prefilter) => {
                app.learning_skills.draft_prefilter = prefilter;
                cx.notify();
            }
            Command::VerifyGrammar => app.learning_skill_verify_grammar(cx),
            Command::CancelGrammar => app.learning_skill_cancel_grammar(cx),
            Command::RecompileHeuristic => app.learning_skill_recompile_heuristic(cx)?,
            Command::ToggleHeuristicEnabled => app.learning_skill_toggle_heuristic_enabled(cx)?,
            Command::ToggleHeuristicScript => app.learning_skill_toggle_heuristic_script(cx),
            Command::MarkAntiExample(skill_id, sentence) => {
                app.learning_skill_mark_anti_example(&skill_id, &sentence, cx)?
            }
            Command::OccurrencesToggleExpand => app.learning_skill_toggle_occurrences_expand(cx),
            Command::OccurrenceFilter(tag) => app.learning_skill_set_occurrence_filter(&tag, cx),
            Command::DraftPreviewToggle => app.learning_skill_toggle_draft_preview(cx),
            Command::OccurrenceAudition(index) => {
                app.learning_skill_toggle_occurrence_audition(index, cx)?
            }
            Command::OccurrenceLocate(index) => {
                app.learning_skill_locate_occurrence(index, window, cx)?
            }
            Command::ToggleExemplar => app.learning_skill_toggle_exemplar(cx)?,
            Command::AddExemplar(id) => app.learning_skill_add_exemplar(&id, cx)?,
            Command::RemoveExemplar(id) => app.learning_skill_remove_exemplar(&id, cx)?,
            Command::ToggleKnowledgeRules => app.learning_skill_toggle_knowledge_rules(window, cx),
            Command::SaveHeuristicPrompt => app.learning_skill_save_heuristic_prompt(window, cx)?,
            Command::ResetHeuristicPrompt => {
                app.learning_skill_reset_heuristic_prompt(window, cx)?
            }
            Command::SetHeuristicCompilerBackend(backend) => {
                app.learning_skill_set_heuristic_compiler_backend(backend, cx)?
            }
            Command::SetHeuristicAgyModel(model) => {
                app.learning_skill_set_heuristic_agy_model(model, cx)?
            }
            Command::OptimizeSelected => app.learning_skill_optimize_selected(cx)?,
            Command::OptimizeSelectedWithFeedback => {
                app.learning_skill_optimize_selected_with_feedback(cx)?
            }
            Command::PromoteOptimizeFeedbackToRule => {
                app.learning_skill_promote_optimize_feedback(window, cx)?
            }
            Command::AcceptOptimization => app.learning_skill_accept_optimization(cx)?,
            Command::EditOptimization => app.learning_skill_edit_optimization(window, cx)?,
            Command::DiscardOptimization => app.learning_skill_discard_optimization(cx),
            Command::ToggleGenerationRules => app.learning_skill_generation_toggle_rules(cx),
            Command::RegenerateDrafts => app.learning_skill_generation_regenerate(cx)?,
            Command::RewriteDraft => app.learning_skill_generation_rewrite_draft(cx)?,
            Command::PromoteFeedbackToRule => {
                app.learning_skill_generation_promote_feedback(window, cx)?
            }
        }
        Ok(())
    }
}
