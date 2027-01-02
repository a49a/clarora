//! Assistant commands own their action effects and execution.
use super::*;
use clarora_gpui::assistant::{
    Comparison, ComparisonEntry, ComparisonModel, ComparisonSide, Reference, ReferenceKind,
    plain_reference,
};
use clarora_gpui::prompt_templates::{self, PromptTemplate, TemplateFieldError};
pub(super) enum Command {
    Assistant,
    Chat,
    AssistantQuote(clarora_gpui::assistant::Reference),
    AssistantQuoteContext(clarora_gpui::assistant::Reference),
    AssistantCurrent,
    AssistantRemove(usize),
    AssistantClearReferences,
    AssistantReferenceDetails,
    AssistantTurnReference(usize),
    AssistantSessions,
    AssistantFullscreen,
    AssistantLegacy,
    AssistantCompareToggle,
    AssistantCompareTarget(ComparisonSide, String),
    AssistantComparisonReasoning(usize, ComparisonSide),
    AssistantComparisonPrimary(usize, ComparisonSide),
    AssistantCopy(String),
    AssistantPrompt(String),
    AssistantTemplatesToggle,
    AssistantTemplatesOpen,
    AssistantTemplateApply(String),
    AssistantTemplateStartNew,
    AssistantTemplateStartEdit(String),
    AssistantTemplateCancelEdit,
    AssistantTemplateSave,
    AssistantTemplateSetDefault(Option<String>),
    AssistantTemplateMove(String, bool),
    AssistantTemplateDelete(String),
    AssistantTemplateRestoreDefaults,
    AssistantTemplateInsertVar,
    SaveAnswer,
    SaveComparisonAnswer(usize, ComparisonSide),
    ChatSession(String),
    ToggleReasoning,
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
            Command::Assistant => {
                if app.assistant_open {
                    app.assistant_open = false;
                    app.assistant.fullscreen = false;
                    app.assistant.templates_open = false;
                    app.assistant.template_editor = crate::assistant_ui::TemplateEditorMode::Closed;
                    app.assistant.template_form_error.clear();
                    if let Some(focus) = app.assistant.return_focus.take() {
                        window.focus(&focus, cx);
                    } else {
                        window.focus(&app.focus, cx);
                    }
                    app.lib.set_setting("assistant_open", "false")?;
                } else {
                    // Audio and video learning have a current material that
                    // should be available to the assistant on open. Refresh an
                    // automatic background that no longer matches this
                    // material, and attach the full transcript whenever the
                    // reference list is empty; this also restores it after a
                    // sent turn or an explicit clear. Other pages keep the
                    // first-conversation rule so unrelated material is not
                    // attached silently.
                    let material_page = matches!(app.page.as_str(), "listening" | "video");
                    let question_empty = app.value(crate::InputKey::Question, cx).trim().is_empty();
                    if material_page && question_empty && app.auto_background_is_stale() {
                        app.assistant.references.clear();
                        app.assistant.expanded = false;
                        app.assistant.auto_background = false;
                        app.assistant.pending_auto_background = false;
                        app.persist_assistant_references()?;
                    }
                    let blank = app.assistant.references.is_empty()
                        && question_empty
                        && (material_page
                            || (!app.assistant.draft_initialized && app.chat.history.is_empty()));
                    if blank {
                        if !(app.page == "listening" && app.audio.blind.enabled) {
                            if let Err(error) = app.attach_current_background(cx) {
                                app.report_status(
                                    FeedbackKind::Info,
                                    format!("未自动加入当前全文背景：{error:#}"),
                                );
                            }
                            if !app.assistant.references.is_empty() {
                                app.assistant.auto_background = true;
                                app.assistant.pending_auto_background = false;
                                app.assistant.draft_initialized = true;
                                app.persist_assistant_references()?;
                            } else if material_page {
                                // Subtitles are still loading; attach them
                                // automatically once `accept_data` delivers them.
                                app.assistant.pending_auto_background = true;
                            }
                        }
                    } else if !app.assistant.references.is_empty()
                        && !app.assistant.draft_initialized
                    {
                        app.assistant.draft_initialized = true;
                        app.persist_assistant_references()?;
                    }
                    app.open_assistant(window, cx);
                    app.inputs
                        .textarea(crate::InputKey::Question)
                        .update(cx, |state, cx| state.focus(window, cx));
                }
            }

            Command::AssistantQuote(reference) => {
                if reference.kind == ReferenceKind::SelectedSubtitle {
                    // A selection made in the English transcript is not backed
                    // by the subtitle-list selection state.
                    if app.page == "video" && app.video.transcript_open {
                        let transcript = app.assistant.offer_transcript.take();
                        app.add_transcript_question_frozen(
                            reference.text,
                            reference.sentence,
                            transcript,
                            reference.source,
                            reference.revision,
                            window,
                            cx,
                        )?;
                        return Ok(());
                    }
                    let key = match app.page.as_str() {
                        "video" => app
                            .video
                            .path
                            .as_ref()
                            .context("请先打开视频")?
                            .to_string_lossy(),
                        "listening" if !app.audio.blind.enabled => {
                            app.audio.current_id.as_str().into()
                        }
                        _ => anyhow::bail!("请重新选择要提问的字幕"),
                    };
                    ensure!(
                        app.subtitle_text
                            .borrow()
                            .selection_matches(&key, &reference.text),
                        "字幕选区已变化，请重新选择"
                    );
                    app.add_subtitle_question(
                        reference.text,
                        reference.sentence,
                        true,
                        window,
                        cx,
                    )?;
                } else {
                    app.add_plain_quote_with_background(reference, window, cx)?;
                }
            }

            Command::AssistantQuoteContext(reference) => {
                app.add_assistant_reference(reference, window, cx)?;
            }

            Command::AssistantCurrent => {
                if app.page == "listening" && app.audio.blind.enabled {
                    app.attach_blind_revealed(window, cx)?;
                    app.report_status(FeedbackKind::Info, "已引用刚才揭晓的一句原文".into());
                    return Ok(());
                }
                if app.page == "video" {
                    app.prepare_video_material(video_qa::Scope::Current)?;
                }
                let text = plain_reference(&app.reference(cx));
                if app.page == "video" {
                    app.add_subtitle_question(text, None, false, window, cx)?;
                } else {
                    app.add_assistant_reference(
                        Reference {
                            text,
                            ..Default::default()
                        },
                        window,
                        cx,
                    )?;
                }
            }

            Command::AssistantRemove(index) => {
                if index < app.assistant.references.len() {
                    app.assistant.references.remove(index);
                    app.assistant.auto_background = false;
                    app.assistant.pending_auto_background = false;
                    app.assistant.pending_auto_template = None;
                    app.assistant.draft_initialized = true;
                    app.clear_failed_assistant_turn();
                    app.persist_assistant_references()?;
                }
            }

            Command::AssistantClearReferences => {
                app.assistant.references.clear();
                app.assistant.expanded = false;
                app.assistant.auto_background = false;
                app.assistant.pending_auto_background = false;
                app.assistant.pending_auto_template = None;
                app.assistant.draft_initialized = true;
                app.clear_failed_assistant_turn();
                app.persist_assistant_references()?;
            }

            Command::AssistantReferenceDetails => app.assistant.expanded = !app.assistant.expanded,

            Command::AssistantTurnReference(index) => {
                app.assistant.expanded_turn = if app.assistant.expanded_turn == Some(index) {
                    None
                } else {
                    Some(index)
                };
            }

            Command::AssistantSessions => {
                let open = !app.assistant.sessions_open;
                app.assistant.sessions_open = open;
                if open {
                    app.assistant.templates_open = false;
                    app.assistant.template_editor = crate::assistant_ui::TemplateEditorMode::Closed;
                    app.assistant.template_form_error.clear();
                }
            }

            Command::AssistantFullscreen => {
                app.assistant.fullscreen = !app.assistant.fullscreen;
            }

            Command::AssistantLegacy => {
                ensure!(!app.chat.running, "请先停止当前回答");
                app.assistant.legacy = !app.assistant.legacy;
                app.assistant.pending = None;
                app.assistant.pending_committed = false;
                app.assistant.auto_applied_template = None;
                app.assistant.active_template_id = None;
                app.assistant.pending_auto_template = None;
                app.assistant.error.clear();
                app.chat_requested_context.clear();
                app.sync_chat(window, cx);
            }

            Command::AssistantCompareToggle => {
                ensure!(
                    app.assistant.enabled && !app.assistant.legacy,
                    "双模型对比仅用于全局学习助手"
                );
                ensure!(
                    !app.chat.running && !app.tasks.foreground.is_running(),
                    "请先等待当前回答结束"
                );
                if app.assistant.compare.enabled {
                    app.assistant.compare.enabled = false;
                } else {
                    let (a, b) = app.assistant_compare_targets()?;
                    app.assistant.compare = clarora_gpui::assistant::ComparePreference {
                        enabled: true,
                        a: a.id,
                        b: b.id,
                    };
                }
                clarora_gpui::assistant::save_compare_preference(&app.lib, &app.assistant.compare)?;
            }

            Command::AssistantCompareTarget(side, id) => {
                ensure!(
                    app.assistant.enabled && !app.assistant.legacy,
                    "双模型对比仅用于全局学习助手"
                );
                ensure!(
                    !app.chat.running && !app.tasks.foreground.is_running(),
                    "请先等待当前回答结束"
                );
                ensure!(app.assistant.compare.enabled, "请先开启双模型对比");
                ensure!(
                    app.assistant_model_targets()
                        .iter()
                        .any(|target| target.id == id),
                    "模型配置不存在，请刷新后重试"
                );
                let (a, b) = app.assistant_compare_targets()?;
                let (mut a, mut b) = (a.id, b.id);
                match side {
                    ComparisonSide::A => {
                        if id == b {
                            b = a;
                        }
                        a = id;
                    }
                    ComparisonSide::B => {
                        if id == a {
                            a = b;
                        }
                        b = id;
                    }
                }
                ensure!(a != b, "请为 A/B 选择两个不同的模型配置");
                app.assistant.compare.a = a;
                app.assistant.compare.b = b;
                clarora_gpui::assistant::save_compare_preference(&app.lib, &app.assistant.compare)?;
            }

            Command::AssistantComparisonReasoning(index, side) => {
                let key = (index, side);
                if !app.assistant.comparison_reasoning.remove(&key) {
                    app.assistant.comparison_reasoning.insert(key);
                }
            }

            Command::AssistantComparisonPrimary(index, side) => {
                ensure!(
                    !app.chat.is_loading() && app.chat.context == app.chat_context_key(cx),
                    "请先恢复会话读取"
                );
                ensure!(!app.tasks.foreground.is_running(), "请等待 AI 回答完成");
                ensure!(app.assistant.pending.is_none(), "请先完成当前回答");
                ensure!(
                    index + 1 == app.chat.history.len(),
                    "只能切换本轮回答的主回答"
                );
                let message = app.chat.history.get(index).context("本轮回答不存在")?;
                let comparison =
                    Comparison::from_message(message).context("本轮没有可切换的双模型回答")?;
                let entry = comparison.entry(side);
                ensure!(entry.succeeded(), "该栏回答未完成，不能作为主回答");
                if comparison.primary == side {
                    return Ok(());
                }
                let mut next = app.chat.history.clone();
                let message = &mut next[index];
                message["content"] = json!(entry.content);
                message["reasoning_content"] = json!(entry.reasoning);
                message["comparison"]["primary"] = json!(side.key());
                let title = app
                    .chat
                    .sessions
                    .iter()
                    .find(|session| session.id == app.chat.id)
                    .map(|session| session.title.clone())
                    .or_else(|| {
                        next[..index]
                            .iter()
                            .rev()
                            .find(|message| message["role"] == "user")
                            .and_then(|message| message["content"].as_str())
                            .map(str::to_owned)
                    })
                    .unwrap_or_else(|| "会话".into());
                clarora_gpui::ai::save_chat(
                    &app.lib,
                    &app.chat.id,
                    &app.chat.context,
                    &title,
                    &next,
                )?;
                app.chat.history = next;
                app.chat.output = entry.content.clone();
                app.chat.reasoning = entry.reasoning.clone();
                let status = match app.ui_lang {
                    UiLang::Zh => format!("后续回答将以 {} 栏为主回答", side.label()),
                    UiLang::Es => {
                        format!("Las próximas respuestas usarán la columna {}", side.label())
                    }
                };
                app.report_status(FeedbackKind::Info, status);
            }

            Command::AssistantCopy(answer) => {
                cx.write_to_clipboard(ClipboardItem::new_string(answer));
            }

            Command::AssistantPrompt(question) => {
                app.assistant.auto_applied_template = None;
                app.assistant.active_template_id = None;
                app.assistant.pending_auto_template = None;
                app.set(crate::InputKey::Question, question, window, cx);
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.focus(window, cx));
            }

            Command::AssistantTemplatesToggle => {
                if !app.assistant_open {
                    app.open_assistant(window, cx);
                }
                let opening = !app.assistant.templates_open;
                app.assistant.templates_open = opening;
                if opening {
                    app.assistant.sessions_open = false;
                } else {
                    app.assistant.template_editor = crate::assistant_ui::TemplateEditorMode::Closed;
                    app.assistant.template_form_error.clear();
                }
            }

            Command::AssistantTemplatesOpen => {
                if !app.assistant_open {
                    app.open_assistant(window, cx);
                }
                app.assistant.templates_open = true;
                app.assistant.sessions_open = false;
            }

            Command::AssistantTemplateApply(id) => {
                let ui = app.ui_lang;
                let template = app
                    .assistant
                    .templates
                    .templates
                    .iter()
                    .find(|template| template.id == id)
                    .cloned()
                    .ok_or_else(|| template_missing_error(ui))?;
                let selection = app.assistant_template_selection();
                let rendered = prompt_templates::render_template(
                    &template,
                    selection.as_deref(),
                    ui,
                    app.settings.target_lang,
                )
                .ok_or_else(|| template_empty_error(ui))?;
                if !app.assistant_open {
                    app.open_assistant(window, cx);
                }
                app.assistant.auto_applied_template = None;
                app.assistant.active_template_id = Some(template.id.clone());
                app.assistant.pending_auto_template = None;
                app.assistant.templates_open = false;
                app.assistant.template_form_error.clear();
                app.set(crate::InputKey::Question, rendered.text, window, cx);
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.focus(window, cx));
                if rendered.selection_truncated {
                    app.report_status(
                        FeedbackKind::Info,
                        ui.text(
                            "选中文字较长，模板内仅展示前 500 字，完整原文已附在下方引用",
                            "Selección larga: la plantilla muestra los primeros 500 car.; el texto completo sigue citado",
                        )
                        .into(),
                    );
                }
            }

            Command::AssistantTemplateStartNew => {
                ensure!(
                    app.assistant.templates.templates.len() < prompt_templates::MAX_TEMPLATES,
                    "{}",
                    app.ui_lang
                        .text("最多保存 12 条模板", "Máximo 12 plantillas",)
                );
                app.assistant.templates_open = true;
                app.assistant.sessions_open = false;
                app.assistant.template_editor = crate::assistant_ui::TemplateEditorMode::New;
                app.assistant.template_form_error.clear();
                app.set(crate::InputKey::TemplateName, "", window, cx);
                app.set(crate::InputKey::TemplateBody, "", window, cx);
                app.inputs.focus(crate::InputKey::TemplateName, window, cx);
            }

            Command::AssistantTemplateStartEdit(id) => {
                let ui = app.ui_lang;
                let template = app
                    .assistant
                    .templates
                    .templates
                    .iter()
                    .find(|template| template.id == id)
                    .cloned()
                    .ok_or_else(|| template_missing_error(ui))?;
                let name = template.effective_name(ui, app.settings.target_lang);
                let body = template.effective_body(ui, app.settings.target_lang);
                app.assistant.templates_open = true;
                app.assistant.sessions_open = false;
                app.assistant.template_editor = crate::assistant_ui::TemplateEditorMode::Edit(id);
                app.assistant.template_form_error.clear();
                app.set(crate::InputKey::TemplateName, name, window, cx);
                app.set(crate::InputKey::TemplateBody, body, window, cx);
                app.inputs.focus(crate::InputKey::TemplateName, window, cx);
            }

            Command::AssistantTemplateCancelEdit => {
                app.assistant.template_editor = crate::assistant_ui::TemplateEditorMode::Closed;
                app.assistant.template_form_error.clear();
            }

            Command::AssistantTemplateSave => {
                let ui = app.ui_lang;
                let name = app.value(crate::InputKey::TemplateName, cx);
                let body = app.value(crate::InputKey::TemplateBody, cx);
                if let Err(error) = prompt_templates::validate_fields(&name, &body) {
                    app.assistant.template_form_error = template_field_message(ui, error);
                    return Ok(());
                }
                let mode = app.assistant.template_editor.clone();
                let mut store = app.assistant.templates.clone();
                let name = name.trim().to_string();
                let body = body.trim().to_string();
                match mode {
                    crate::assistant_ui::TemplateEditorMode::New => {
                        if store.templates.len() >= prompt_templates::MAX_TEMPLATES {
                            app.assistant.template_form_error = ui
                                .text("最多保存 12 条模板", "Máximo 12 plantillas")
                                .to_string();
                            return Ok(());
                        }
                        store.templates.push(PromptTemplate {
                            id: format!("tpl-{}", id()),
                            name,
                            body,
                            builtin: None,
                            customized: true,
                        });
                    }
                    crate::assistant_ui::TemplateEditorMode::Edit(template_id) => {
                        let Some(template) = store
                            .templates
                            .iter_mut()
                            .find(|template| template.id == template_id)
                        else {
                            app.assistant.template_form_error = ui
                                .text("模板不存在，请刷新后重试", "La plantilla ya no existe")
                                .to_string();
                            return Ok(());
                        };
                        template.name = name;
                        template.body = body;
                        template.customized = true;
                    }
                    crate::assistant_ui::TemplateEditorMode::Closed => {
                        app.assistant.template_form_error = ui
                            .text("请先新建或编辑模板", "Crea o edita una plantilla primero")
                            .to_string();
                        return Ok(());
                    }
                }
                match prompt_templates::save(&app.lib, &store) {
                    Ok(()) => {
                        app.assistant.templates = store;
                        app.assistant.pending_auto_template = None;
                        app.assistant.template_editor =
                            crate::assistant_ui::TemplateEditorMode::Closed;
                        app.assistant.template_form_error.clear();
                        app.report_status(
                            FeedbackKind::Info,
                            ui.text("模板已保存", "Plantilla guardada").into(),
                        );
                    }
                    Err(error) => {
                        app.assistant.template_form_error = match ui {
                            UiLang::Zh => format!("保存模板失败：{error:#}"),
                            UiLang::Es => format!("No se pudo guardar la plantilla: {error:#}"),
                        };
                    }
                }
            }

            Command::AssistantTemplateSetDefault(default) => {
                let ui = app.ui_lang;
                let mut store = app.assistant.templates.clone();
                if let Some(id) = &default {
                    let template = store
                        .templates
                        .iter()
                        .find(|template| template.id == *id)
                        .ok_or_else(|| template_missing_error(ui))?;
                    ensure!(
                        !template
                            .effective_body(ui, app.settings.target_lang)
                            .trim()
                            .is_empty(),
                        "{}",
                        ui.text("模板正文为空，无法设为默认", "La plantilla está vacía")
                    );
                }
                store.default_id = default;
                prompt_templates::save(&app.lib, &store)?;
                let message = if let Some(id) = store.default_id.as_deref() {
                    let name = store
                        .templates
                        .iter()
                        .find(|template| template.id == id)
                        .map(|template| template.effective_name(ui, app.settings.target_lang))
                        .unwrap_or_default();
                    match ui {
                        UiLang::Zh => format!("已将“{name}”设为划词默认模板"),
                        UiLang::Es => format!("«{name}» se usará al preguntar con selección"),
                    }
                } else {
                    ui.text("已取消划词默认模板", "Plantilla predeterminada desactivada")
                        .to_string()
                };
                app.assistant.templates = store;
                app.assistant.pending_auto_template = None;
                app.report_status(FeedbackKind::Info, message);
            }

            Command::AssistantTemplateMove(id, up) => {
                let ui = app.ui_lang;
                let index = app
                    .assistant
                    .templates
                    .templates
                    .iter()
                    .position(|template| template.id == id)
                    .ok_or_else(|| template_missing_error(ui))?;
                let target = if up {
                    index.checked_sub(1)
                } else {
                    (index + 1 < app.assistant.templates.templates.len()).then_some(index + 1)
                };
                if let Some(target) = target {
                    let mut store = app.assistant.templates.clone();
                    store.templates.swap(index, target);
                    prompt_templates::save(&app.lib, &store)?;
                    app.assistant.templates = store;
                }
            }

            Command::AssistantTemplateDelete(id) => {
                let ui = app.ui_lang;
                let mut store = app.assistant.templates.clone();
                let before = store.templates.len();
                store.templates.retain(|template| template.id != id);
                ensure!(
                    store.templates.len() < before,
                    "{}",
                    ui.text("模板不存在，请刷新后重试", "La plantilla ya no existe")
                );
                if store.default_id.as_deref() == Some(id.as_str()) {
                    store.default_id = None;
                }
                prompt_templates::save(&app.lib, &store)?;
                app.assistant.templates = store;
                app.assistant.pending_auto_template = None;
                if app.assistant.active_template_id.as_deref() == Some(id.as_str()) {
                    app.assistant.active_template_id = None;
                }
                if matches!(
                    &app.assistant.template_editor,
                    crate::assistant_ui::TemplateEditorMode::Edit(editing) if editing == &id
                ) {
                    app.assistant.template_editor = crate::assistant_ui::TemplateEditorMode::Closed;
                    app.assistant.template_form_error.clear();
                }
            }

            Command::AssistantTemplateRestoreDefaults => {
                let ui = app.ui_lang;
                let mut store = app.assistant.templates.clone();
                if let Err(removals) = store.restore_builtins() {
                    let message = match ui {
                        UiLang::Zh => {
                            format!("请先删除 {removals} 条自定义模板，再恢复内置模板")
                        }
                        UiLang::Es => format!(
                            "Elimina primero {removals} plantilla(s) personalizada(s) para restaurar las predefinidas"
                        ),
                    };
                    app.assistant.template_form_error = message.clone();
                    app.report_status(FeedbackKind::Error, message);
                    return Ok(());
                }
                prompt_templates::save(&app.lib, &store)?;
                app.assistant.templates = store;
                app.assistant.pending_auto_template = None;
                if app
                    .assistant
                    .active_template_id
                    .as_deref()
                    .is_some_and(|active| {
                        !app.assistant
                            .templates
                            .templates
                            .iter()
                            .any(|template| template.id == active)
                    })
                {
                    app.assistant.active_template_id = None;
                }
                app.assistant.template_form_error.clear();
                let restored = !app.assistant.templates.needs_builtin_restore();
                let (kind, message) = if restored {
                    (
                        FeedbackKind::Info,
                        ui.text(
                            "已恢复内置模板，自定义模板保持不变",
                            "Plantillas predefinidas restauradas; las personalizadas se conservan",
                        )
                        .to_string(),
                    )
                } else {
                    (
                        FeedbackKind::Error,
                        ui.text(
                            "未能恢复全部内置模板，请检查模板列表",
                            "No se pudieron restaurar todas las plantillas predefinidas; revisa la lista",
                        )
                        .to_string(),
                    )
                };
                app.report_status(kind, message);
            }

            Command::AssistantTemplateInsertVar => {
                ensure!(
                    app.assistant.template_editor
                        != crate::assistant_ui::TemplateEditorMode::Closed,
                    "{}",
                    app.ui_lang
                        .text("请先新建或编辑模板", "Crea o edita una plantilla primero")
                );
                let body = app.value(crate::InputKey::TemplateBody, cx);
                let updated = if body.trim().is_empty() {
                    prompt_templates::SELECTION_VARIABLE.to_string()
                } else if body.chars().last().is_some_and(|ch| ch.is_whitespace()) {
                    format!("{body}{}", prompt_templates::SELECTION_VARIABLE)
                } else {
                    format!("{body} {}", prompt_templates::SELECTION_VARIABLE)
                };
                app.set(crate::InputKey::TemplateBody, updated, window, cx);
                app.assistant.template_form_error.clear();
                app.inputs.focus(crate::InputKey::TemplateBody, window, cx);
            }

            Command::ToggleReasoning => app.chat.reasoning_open = !app.chat.reasoning_open,

            Command::ChatSession(session) => {
                app.cancel_chat_task();
                app.chat_requested_context.clear();
                app.sync_chat(window, cx);
                ensure!(
                    !app.chat.is_loading() && app.chat.context == app.chat_context_key(cx),
                    "请先恢复材料会话读取"
                );
                ensure!(!app.chat.is_loading(), "正在读取材料会话，请稍候");
                let draft = app.value(crate::InputKey::Question, cx);
                app.chat.select(&session, &draft)?;
                app.assistant.pending = None;
                app.assistant.pending_committed = false;
                app.assistant.error.clear();
                app.assistant.expanded_turn = None;
                app.assistant.sessions_open = false;
                app.assistant.auto_applied_template = None;
                app.assistant.active_template_id = None;
                app.assistant.pending_auto_template = None;
                if session.is_empty() {
                    app.assistant.references.clear();
                    app.assistant.auto_background = false;
                    app.assistant.pending_auto_background = false;
                    app.assistant.draft_initialized = false;
                    app.persist_assistant_references()?;
                } else {
                    app.assistant.draft_initialized = true;
                    app.persist_assistant_references()?;
                }
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.focus(window, cx));
            }

            Command::Chat => {
                ensure!(
                    app.assistant.enabled
                        || !matches!(app.page.as_str(), "flashcard" | "discover")
                        || app.cards_ready(),
                    "正在读取学习卡片，请稍候"
                );
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "已有任务正在执行，请完成或取消后重试"
                );
                app.chat_requested_context.clear();
                app.sync_chat(window, cx);
                ensure!(
                    !app.chat.is_loading() && app.chat.context == app.chat_context_key(cx),
                    "请先恢复材料会话读取"
                );
                if app.chat.id.is_empty() {
                    app.chat.id = id();
                }
                let session_id = app.chat.id.clone();
                let context = app.chat.context.clone();
                app.assistant.draft_initialized = true;
                if app.page == "video" {
                    app.ensure_video_question_context(window, cx)?;
                }
                let question = app.value(crate::InputKey::Question, cx);
                let references = app.assistant.references.clone();
                clarora_gpui::assistant::validate(&references)?;
                let global = app.assistant.enabled;
                let passage = if global {
                    references
                        .iter()
                        .map(|r| r.text.clone())
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    clarora_gpui::assistant::plain_reference(&app.reference(cx))
                };
                let video_material = if !global && app.page == "video" {
                    if app.video.material.is_none() {
                        app.prepare_video_material(video_qa::Scope::All)?;
                    }
                    Some(app.video.material.clone().context(
                        if app.video.material_error.is_empty() {
                            "请先生成字幕并选择提问范围".to_string()
                        } else {
                            app.video.material_error.clone()
                        },
                    )?)
                } else {
                    None
                };
                let history = app.outbound_chat_history();
                ensure!(!question.trim().is_empty(), "请输入问题");
                let compare_targets =
                    if global && !app.assistant.legacy && app.assistant.compare.enabled {
                        Some(app.assistant_compare_targets()?)
                    } else {
                        None
                    };
                app.assistant.pending_auto_template = None;
                app.assistant.pending_committed = false;
                app.chat.output.clear();
                app.chat.reasoning.clear();
                app.assistant.failed_output.clear();
                app.assistant.failed_comparison = None;
                if let Some((a, b)) = &compare_targets {
                    app.chat.begin_comparison(
                        ComparisonModel::from_target(a),
                        ComparisonModel::from_target(b),
                    );
                } else {
                    app.chat.clear_comparison();
                }
                if global {
                    app.assistant.pending = Some((question.clone(), references.clone()));
                    app.assistant.error.clear();
                    app.assistant.expanded_turn = None;
                }
                let request = app.chat.begin_request();
                app.begin_chat_task(if global {TaskScope::Application}else{TaskScope::Material},"AI 正在回答…", request.clone(), move |lib, cancel, tx| {
                    if let Some((target_a, target_b)) = compare_targets {
                        if cancel.load(Ordering::SeqCst) {
                            anyhow::bail!("已取消");
                        }
                        let messages = clarora_gpui::assistant::messages_for(
                            &question,
                            &references,
                            &history,
                            clarora_gpui::language::TargetLang::from_library(&lib),
                        )?;
                        let a_model = ComparisonModel::from_target(&target_a);
                        let b_model = ComparisonModel::from_target(&target_b);
                        let (result_a, result_b) = std::thread::scope(|scope| {
                            let lib_a = lib.clone();
                            let cancel_a = cancel.clone();
                            let tx_a = tx.clone();
                            let request_a = request.clone();
                            let messages_a = messages.clone();
                            let handle_a = scope.spawn(move || {
                                let mut last = ai::ChatReply::default();
                                let result = {
                                    let mut notify = |chunk: ai::ChatReply| {
                                        last = chunk.clone();
                                        let _ = tx_a.send(TaskUpdate::ComparisonChunk {
                                            request: request_a.clone(),
                                            side: ComparisonSide::A,
                                            chunk,
                                        });
                                    };
                                    clarora_gpui::ai::chat_messages_with_target(
                                        &lib_a,
                                        &target_a,
                                        messages_a,
                                        &cancel_a,
                                        &mut notify,
                                    )
                                    .map_err(|error| format!("{error:#}"))
                                };
                                let _ = tx_a.send(TaskUpdate::ComparisonDone {
                                    request: request_a,
                                    side: ComparisonSide::A,
                                    result: result.clone(),
                                });
                                (result, last)
                            });
                            let lib_b = lib.clone();
                            let cancel_b = cancel.clone();
                            let tx_b = tx.clone();
                            let request_b = request.clone();
                            let messages_b = messages;
                            let handle_b = scope.spawn(move || {
                                let mut last = ai::ChatReply::default();
                                let result = {
                                    let mut notify = |chunk: ai::ChatReply| {
                                        last = chunk.clone();
                                        let _ = tx_b.send(TaskUpdate::ComparisonChunk {
                                            request: request_b.clone(),
                                            side: ComparisonSide::B,
                                            chunk,
                                        });
                                    };
                                    clarora_gpui::ai::chat_messages_with_target(
                                        &lib_b,
                                        &target_b,
                                        messages_b,
                                        &cancel_b,
                                        &mut notify,
                                    )
                                    .map_err(|error| format!("{error:#}"))
                                };
                                let _ = tx_b.send(TaskUpdate::ComparisonDone {
                                    request: request_b,
                                    side: ComparisonSide::B,
                                    result: result.clone(),
                                });
                                (result, last)
                            });
                            let fallback = |error: &str| {
                                (
                                    Err(error.to_string()),
                                    ai::ChatReply::default(),
                                )
                            };
                            let a = handle_a
                                .join()
                                .unwrap_or_else(|_| fallback("后台任务异常结束，请重试"));
                            let b = handle_b
                                .join()
                                .unwrap_or_else(|_| fallback("后台任务异常结束，请重试"));
                            (a, b)
                        });
                        if cancel.load(Ordering::SeqCst) {
                            anyhow::bail!("已取消");
                        }
                        let to_entry = |model: ComparisonModel,
                                        (result, last): (
                            std::result::Result<ai::ChatReply, String>,
                            ai::ChatReply,
                        )|
                         -> ComparisonEntry {
                            match result {
                                Ok(reply) => ComparisonEntry {
                                    model,
                                    content: reply.answer,
                                    reasoning: reply.reasoning,
                                    error: String::new(),
                                },
                                Err(error) => ComparisonEntry {
                                    model,
                                    content: last.answer,
                                    reasoning: last.reasoning,
                                    error,
                                },
                            }
                        };
                        let a_entry = to_entry(a_model, result_a);
                        let b_entry = to_entry(b_model, result_b);
                        let a_ok = a_entry.succeeded();
                        let b_ok = b_entry.succeeded();
                        if !a_ok && !b_ok {
                            anyhow::bail!(
                                "双模型均未完成回答。A：{}；B：{}",
                                a_entry.error,
                                b_entry.error
                            );
                        }
                        let comparison = Comparison {
                            primary: if a_ok {
                                ComparisonSide::A
                            } else {
                                ComparisonSide::B
                            },
                            a: a_entry,
                            b: b_entry,
                        };
                        let primary = comparison.primary;
                        let primary_entry = comparison.entry(primary);
                        let answer = primary_entry.content.clone();
                        let reasoning = primary_entry.reasoning.clone();
                        let mut assistant_message = json!({
                            "role": "assistant",
                            "content": answer,
                            "reasoning_content": reasoning
                        });
                        assistant_message["comparison"] = serde_json::to_value(&comparison)?;
                        let mut next = history;
                        next.push(clarora_gpui::assistant::user_turn(&question, &references));
                        next.push(assistant_message);
                        if next.len() > 60 {
                            next.drain(..next.len() - 60);
                        }
                        ai::save_chat(&lib, &session_id, &context, &question, &next)?;
                        return Ok(Outcome::Output(answer));
                    }
                    let mut notify=|chunk|{let _=tx.send(TaskUpdate::Chunk(request.clone(), chunk));};
                    let video_material=video_material.map(|mut material|{material.text=clarora_gpui::assistant::plain_reference(&material.text);material});
                    let reply=if global {clarora_gpui::assistant::ask(&lib,&question,&references,&history,&cancel,&mut notify)?}else if let Some(material)=video_material {
                        video_qa::ask(&lib,&question,&material,&history,&cancel,&mut notify)?
                    }else{ai::chat_stream(&lib,&question,&passage,&history,&cancel,&mut notify)?};
                    ensure!(!cancel.load(Ordering::SeqCst), "已取消");
                    let mut next = history;
                    next.push(if global {clarora_gpui::assistant::user_turn(&question,&references)}else{json!({"role":"user","content":question,"reference":passage})});
                    next.push(json!({"role":"assistant","content":reply.answer,"reasoning_content":reply.reasoning}));
                    if next.len() > 60 {
                        next.drain(..next.len() - 60);
                    }
                    ai::save_chat(&lib, &session_id, &context, &question, &next)?;
                    Ok(Outcome::Output(reply.answer))
                });
            }

            Command::SaveAnswer => {
                ensure!(
                    !app.chat.is_loading() && app.chat.context == app.chat_context_key(cx),
                    "请先等待当前材料会话读取完成"
                );
                ensure!(!app.tasks.foreground.is_running(), "请等待 AI 回答完成");
                let answer = app
                    .chat
                    .history
                    .last()
                    .filter(|m| m["role"] == "assistant")
                    .and_then(|m| m["content"].as_str())
                    .context("请先完成一次 AI 回答")?;
                ensure!(
                    !answer.trim().is_empty() && answer == app.chat.output,
                    "当前回答未完整保存，请完成回答后再存卡"
                );
                let question = app
                    .chat
                    .history
                    .iter()
                    .rev()
                    .find(|m| m["role"] == "user")
                    .and_then(|m| m["content"].as_str())
                    .context("会话缺少问题")?;
                let reference = app
                    .chat
                    .history
                    .iter()
                    .rev()
                    .find(|m| m["role"] == "user")
                    .map(saved_card_context)
                    .unwrap_or_default();
                app.lib.put("ai_cards",json!({"id":id(),"question":question,"answer":answer,"context_text":reference,"created_at":now()}))?;
                app.report_status(FeedbackKind::Info, "已存为 AI 问答卡".into());
            }

            Command::SaveComparisonAnswer(index, side) => {
                ensure!(
                    !app.chat.is_loading() && app.chat.context == app.chat_context_key(cx),
                    "请先等待当前材料会话读取完成"
                );
                ensure!(!app.tasks.foreground.is_running(), "请等待 AI 回答完成");
                let message = app.chat.history.get(index).context("回答不存在")?;
                let comparison = Comparison::from_message(message).context("本轮没有双模型回答")?;
                let entry = comparison.entry(side);
                ensure!(entry.succeeded(), "该栏回答未完成，不能存为问答卡");
                let question_message = app.chat.history[..index]
                    .iter()
                    .rev()
                    .find(|m| m["role"] == "user")
                    .context("会话缺少问题")?;
                let question = question_message["content"]
                    .as_str()
                    .context("会话缺少问题")?;
                let context_text = saved_card_context(question_message);
                app.lib.put("ai_cards",json!({"id":id(),"question":question,"answer":entry.content,"context_text":context_text,"created_at":now()}))?;
                app.report_status(FeedbackKind::Info, "已存为 AI 问答卡".into());
            }
        }
        Ok(())
    }
}

// Completion policy belongs to this domain: cancellation may race a durable commit.
pub(super) enum Completed {
    Output(String),
}
impl Completed {
    pub(super) fn apply(
        self,
        app: &mut AppView,
        context: &mut Completion,
        _window: &mut Window,
        _cx: &mut Context<AppView>,
    ) {
        match self {
            Completed::Output(s) if !context.cancelled => {
                if context.chat {
                    app.chat.output = s;
                } else {
                    app.output = s;
                }
                app.report_status(FeedbackKind::Info, "已完成".into());
            }

            _ => app.report_status(FeedbackKind::Info, "已取消".into()),
        }
    }
}

impl AppView {
    fn sync_comparison_output(&mut self) {
        let Some((output, reasoning)) = self.chat.comparison.as_ref().map(|run| {
            let slot = run.side(run.preferred_primary());
            (slot.content.clone(), slot.reasoning.clone())
        }) else {
            return;
        };
        self.chat.output = output;
        self.chat.reasoning = reasoning;
    }
    pub(crate) fn update_chat_task(
        &mut self,
        request: &clarora_gpui::chat_store::Request,
        chunk: ai::ChatReply,
    ) {
        if self.tasks.chat_request.as_ref() == Some(request)
            && self.chat.accepts(request)
            && self
                .tasks
                .foreground
                .cancel_token()
                .is_some_and(|t| !t.load(Ordering::SeqCst))
        {
            self.chat.output = chunk.answer;
            self.chat.reasoning = chunk.reasoning;
        }
    }
    pub(crate) fn update_comparison_chunk(
        &mut self,
        request: &clarora_gpui::chat_store::Request,
        side: ComparisonSide,
        chunk: ai::ChatReply,
    ) {
        if self.tasks.chat_request.as_ref() == Some(request)
            && self.chat.accepts(request)
            && self
                .tasks
                .foreground
                .cancel_token()
                .is_some_and(|t| !t.load(Ordering::SeqCst))
        {
            self.chat.update_comparison_chunk(side, &chunk);
            self.sync_comparison_output();
        }
    }
    pub(crate) fn finish_comparison_side(
        &mut self,
        request: &clarora_gpui::chat_store::Request,
        side: ComparisonSide,
        result: &std::result::Result<ai::ChatReply, String>,
    ) {
        if self.tasks.chat_request.as_ref() == Some(request) && self.chat.accepts(request) {
            self.chat.finish_comparison_side(side, result);
            self.sync_comparison_output();
        }
    }
    pub(crate) fn accept_chat_task(
        &mut self,
        request: &clarora_gpui::chat_store::Request,
        cancelled: bool,
        result: &Result<Outcome, String>,
    ) -> bool {
        if !self.chat.finish_request(request) {
            // A displaced request may have committed. Refresh the index without painting it.
            if let Err(error) = self.chat.refresh() {
                self.report_status(FeedbackKind::Error, format!("刷新会话失败：{error:#}"));
            }
            return false;
        }
        self.assistant.pending_auto_template = None;
        self.assistant.pending_committed = !cancelled && result.is_ok();
        if self.assistant.enabled {
            if cancelled || result.is_err() {
                self.assistant.failed_output = self.chat.output.clone();
                if cancelled {
                    self.chat.mark_comparison_cancelled();
                } else if let Err(error) = result
                    && let Some(run) = &mut self.chat.comparison
                {
                    for side in ComparisonSide::ALL {
                        let slot = run.side_mut(side);
                        if !slot.finished && slot.error.is_empty() {
                            slot.finished = true;
                            slot.error = error.clone();
                        }
                    }
                }
                self.assistant.failed_comparison = self.chat.comparison.clone();
            } else {
                self.assistant.failed_comparison = None;
            }
            self.assistant.error = if cancelled {
                "已停止回答。问题和引用已保留，可再次发送。".into()
            } else if let Err(error) = result {
                format!("回答未完成：{error:#}。问题和引用已保留。")
            } else {
                String::new()
            };
        }
        true
    }
    pub(crate) fn cancel_chat_task(&self) {
        if self
            .tasks
            .chat_request
            .as_ref()
            .is_some_and(|request| self.chat.accepts(request))
        {
            self.tasks.foreground.cancel();
        }
    }
}

fn saved_card_context(message: &Value) -> String {
    message["reference"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| {
            clarora_gpui::assistant::references(message)
                .iter()
                .map(|reference| reference.text.clone())
                .collect::<Vec<_>>()
                .join("\n\n")
        })
}

fn template_missing_error(ui: UiLang) -> anyhow::Error {
    anyhow::anyhow!(ui.text("模板不存在，请刷新后重试", "La plantilla ya no existe"))
}

fn template_empty_error(ui: UiLang) -> anyhow::Error {
    anyhow::anyhow!(ui.text("模板正文为空", "La plantilla está vacía"))
}

fn template_field_message(ui: UiLang, error: TemplateFieldError) -> String {
    match error {
        TemplateFieldError::Name => ui
            .text(
                "请输入模板名称（最多 24 字）",
                "Introduce un nombre (máx. 24 caracteres)",
            )
            .to_string(),
        TemplateFieldError::Body => ui
            .text(
                "请输入提问内容（最多 2,000 字）",
                "Introduce la pregunta (máx. 2.000 caracteres)",
            )
            .to_string(),
    }
}
