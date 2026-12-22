//! Assistant commands own their action effects and execution.
use super::*;
use clarora_gpui::assistant::{Reference, ReferenceKind, plain_reference};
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
    AssistantWide,
    AssistantLegacy,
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
                    app.add_subtitle_question(reference.text, true, window, cx)?;
                } else {
                    app.add_assistant_reference_with_template(reference, true, window, cx)?;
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
                    app.add_subtitle_question(text, false, window, cx)?;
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

            Command::AssistantWide => app.assistant.width_mode = app.assistant.width_mode.next(),

            Command::AssistantLegacy => {
                ensure!(!app.chat.running, "请先停止当前回答");
                app.assistant.legacy = !app.assistant.legacy;
                app.assistant.pending = None;
                app.assistant.auto_applied_template = None;
                app.assistant.pending_auto_template = None;
                app.assistant.error.clear();
                app.chat_requested_context.clear();
                app.sync_chat(window, cx);
            }

            Command::AssistantCopy(answer) => {
                cx.write_to_clipboard(ClipboardItem::new_string(answer));
            }

            Command::AssistantPrompt(question) => {
                app.assistant.auto_applied_template = None;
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
                app.assistant.error.clear();
                app.assistant.expanded_turn = None;
                app.assistant.sessions_open = false;
                app.assistant.auto_applied_template = None;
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
                app.assistant.auto_applied_template = None;
                app.assistant.pending_auto_template = None;
                app.chat.output.clear();
                app.chat.reasoning.clear();
                if global {
                    app.assistant.pending = Some((question.clone(), references.clone()));
                    app.assistant.error.clear();
                    app.assistant.expanded_turn = None;
                }
                let request = app.chat.begin_request();
                app.begin_chat_task(if global {TaskScope::Application}else{TaskScope::Material},"AI 正在回答…", request.clone(), move |lib, cancel, tx| {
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
                    .and_then(|m| m["reference"].as_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        app.chat
                            .history
                            .iter()
                            .rev()
                            .find(|m| m["role"] == "user")
                            .map(clarora_gpui::assistant::references)
                            .unwrap_or_default()
                            .iter()
                            .map(|r| r.text.clone())
                            .collect::<Vec<_>>()
                            .join("\n\n")
                    });
                app.lib.put("ai_cards",json!({"id":id(),"question":question,"answer":answer,"context_text":reference,"created_at":now()}))?;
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
        self.assistant.auto_applied_template = None;
        self.assistant.pending_auto_template = None;
        if self.assistant.enabled {
            if cancelled || result.is_err() {
                self.assistant.failed_output = self.chat.output.clone();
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
