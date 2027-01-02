//! Settings commands own their action effects and execution.
use super::*;
pub(super) enum Command {
    ChatGpt(chatgpt_ui::Command),
    SelectTab(app_state::SettingsTab),
    TelemetryEnabled(bool),
    TelemetryPreview,
    TelemetryReset,
    ToggleDisclosure(app_state::SettingsDisclosure),
    SaveAi,
    SaveAiProfile,
    ToggleSaveAiProfile(bool),
    SaveTranscription,
    SaveDailyLimit,
    SaveSkillPromptConstraints,
    ResetSkillPromptConstraints,
    TranslationLang(String),
    UiLanguage(String),
    SelectAiProfile(String),
    SelectAiProvider(String),
    SelectAiReasoningEffort(String),
    CredentialMode(bool),
    ImportLegacyCredentials,
    SaveStorage,
    SaveStorageProfile,
    RenameStorageProfile,
    DeleteStorageProfile(String),
    SelectStorageProfile(String),
    Models(String),
    SelectModel(String),
    BackupScope(bool),
    EstimateBackup,
    PreviewMediaRelease,
    PreviewUnreferencedVideoCache,
    ConfirmMediaRelease,
    CancelMediaRelease,
    MediaReleaseDetails,
    RestoreReleasedMedia(clarora_gpui::local_cache::Released),
    Theme,
}
impl Command {
    pub(super) fn effects(&self, _app: &AppView) -> Effects {
        Effects {
            refresh_data: matches!(
                self,
                Command::SaveAi
                    | Command::SaveAiProfile
                    | Command::SaveTranscription
                    | Command::SaveDailyLimit
                    | Command::SelectAiProfile(_)
                    | Command::SaveStorage
                    | Command::SaveStorageProfile
                    | Command::RenameStorageProfile
                    | Command::DeleteStorageProfile(_)
                    | Command::SelectStorageProfile(_)
            ),
            ..Effects::default()
        }
    }
    pub(super) fn execute(
        self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        match self {
            Command::TelemetryEnabled(enabled) => app.request_telemetry_change(Some(enabled))?,
            Command::TelemetryPreview => {
                app.telemetry_ui.preview_open = !app.telemetry_ui.preview_open;
            }
            Command::TelemetryReset => app.request_telemetry_change(None)?,
            Command::SelectTab(tab) => {
                app.settings.active_tab = tab;
            }
            Command::ToggleDisclosure(disclosure) => {
                use app_state::SettingsDisclosure as Disclosure;
                match disclosure {
                    Disclosure::TranscriptionAdvanced => {
                        let auto = app.data.saved_ai.as_ref().is_some_and(|config| {
                            config.engine == "compatible"
                                || !ai::LOCAL_MODELS
                                    .iter()
                                    .any(|spec| spec.id == config.local_model)
                        });
                        let current = app.settings.transcription_advanced_open.unwrap_or(auto);
                        app.settings.transcription_advanced_open = Some(!current);
                    }
                    Disclosure::TranscriptionHelp => {
                        app.settings.transcription_help_open =
                            !app.settings.transcription_help_open;
                    }
                    Disclosure::StorageForm => {
                        let current = app
                            .settings
                            .storage_form_open
                            .unwrap_or(app.data.storage_profiles.is_empty());
                        app.settings.storage_form_open = Some(!current);
                    }
                    Disclosure::CloudRetention => {
                        let current = app
                            .settings
                            .cloud_retention_open
                            .unwrap_or(app.cloud.plan.is_some());
                        app.settings.cloud_retention_open = Some(!current);
                    }
                    Disclosure::BackupProtocol => {
                        app.settings.backup_protocol_open = !app.settings.backup_protocol_open;
                    }
                    Disclosure::RuntimeDetails => {
                        let missing = app
                            .settings
                            .runtime
                            .components
                            .iter()
                            .any(|component| !component.passed);
                        let current = app.settings.runtime_details_open.unwrap_or(missing);
                        app.settings.runtime_details_open = Some(!current);
                    }
                }
            }
            Command::BackupScope(full) => {
                ensure!(
                    !app.tasks.foreground.is_running() && !app.tasks.cloud.is_running(),
                    "请先完成或取消当前备份任务再切换范围"
                );
                let scope = if full {
                    clarora_gpui::backup::BackupScope::Full
                } else {
                    clarora_gpui::backup::BackupScope::Light
                };
                app.lib
                    .set_setting("backup_scope_v1", if full { "full" } else { "light" })?;
                app.settings.backup_scope = scope;
                app.settings.backup_estimate = None;
                app.settings.backup_estimate_error = None;
                app.report_status(
                    FeedbackKind::Info,
                    format!("备份范围：{}", app.settings.backup_scope.label()),
                );
            }
            Command::EstimateBackup => {
                ensure!(
                    !app.tasks.foreground.is_running() && !app.tasks.cloud.is_running(),
                    "请先完成或取消当前任务再估算备份大小"
                );
                if app.settings.backup_estimate_loading {
                    return Ok(());
                }
                app.settings.backup_estimate_loading = true;
                app.settings.backup_estimate_error = None;
                let started = app.begin_scoped(
                    TaskScope::Application,
                    "正在估算备份大小…",
                    move |lib, cancel, _| {
                        let light =
                            backup::estimate_with_cancel(&lib, backup::BackupScope::Light, &cancel);
                        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                            anyhow::bail!("已取消");
                        }
                        let full =
                            backup::estimate_with_cancel(&lib, backup::BackupScope::Full, &cancel);
                        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                            anyhow::bail!("已取消");
                        }
                        Ok(match (light, full) {
                            (Ok(light), Ok(full)) => Outcome::BackupEstimated(light, full),
                            (Err(error), _) | (_, Err(error)) => {
                                Outcome::BackupEstimateFailed(format!("{error:#}"))
                            }
                        })
                    },
                );
                if !started {
                    app.settings.backup_estimate_loading = false;
                    app.settings.backup_estimate_error =
                        Some("无法启动估算任务，请稍后重试".into());
                }
            }

            Command::SelectAiProvider(provider) => {
                let previous = app.value(crate::InputKey::AiProvider, cx);
                let provider = match provider.as_str() {
                    ai::PROVIDER_OPENCODE_GO => ai::PROVIDER_OPENCODE_GO,
                    ai::PROVIDER_DEEPSEEK => ai::PROVIDER_DEEPSEEK,
                    _ => ai::PROVIDER_CUSTOM,
                };
                let current_model = app.value(crate::InputKey::Model, cx);
                app.set(crate::InputKey::AiProvider, provider, window, cx);
                if let Some(model) = ai::sync_provider_model(&previous, provider, &current_model) {
                    app.set(crate::InputKey::Model, model, window, cx);
                }
                match provider {
                    ai::PROVIDER_OPENCODE_GO => {
                        app.set(
                            crate::InputKey::BaseUrl,
                            ai::OPENCODE_GO_BASE_URL,
                            window,
                            cx,
                        );
                        app.report_status(
                            FeedbackKind::Info,
                            "已选择 OpenCode Go：保存时会使用官方 Base URL，并自动发送会话标识与 Clarora User-Agent".into(),
                        );
                    }
                    ai::PROVIDER_DEEPSEEK => {
                        app.set(crate::InputKey::BaseUrl, ai::DEEPSEEK_BASE_URL, window, cx);
                        app.report_status(
                            FeedbackKind::Info,
                            "已选择 DeepSeek：保存时会使用官方 Base URL，模型可用 deepseek-flash 或 deepseek-v4-pro".into(),
                        );
                    }
                    _ => {
                        app.report_status(FeedbackKind::Info, "已选择自定义 OpenAI 兼容服务".into())
                    }
                }
            }

            Command::SelectAiReasoningEffort(effort) => {
                let effort = ai::normalize_reasoning_effort(&effort)?;
                app.set(crate::InputKey::AiReasoningEffort, effort, window, cx);
                cx.notify();
            }

            Command::CredentialMode(enabled) => {
                ensure!(
                    !app.tasks.foreground.is_running()
                        && app.tasks.video_job.is_none()
                        && !app.tasks.audio_subtitles.lane.is_running()
                        && !app.chat.running
                        && !app.chatgpt.busy(),
                    "请先完成或取消当前任务再切换密钥存储模式"
                );
                app.begin_scoped(
                    TaskScope::Application,
                    "正在切换密钥存储模式…",
                    move |lib, _, _| {
                        credentials::set_secure_mode(&lib, enabled)?;
                        Ok(Outcome::CredentialMode(enabled))
                    },
                );
            }

            Command::ImportLegacyCredentials => {
                ensure!(
                    !app.tasks.foreground.is_running()
                        && app.tasks.video_job.is_none()
                        && !app.tasks.audio_subtitles.lane.is_running()
                        && !app.chat.running
                        && !app.chatgpt.busy(),
                    "请先完成或取消当前任务"
                );
                app.begin_scoped(
                    TaskScope::Application,
                    "正在导入旧钥匙串密钥，系统可能要求一次授权…",
                    move |lib, _, _| {
                        let count = credentials::import_legacy(&lib)?;
                        Ok(Outcome::Message(format!(
                            "已导入 {count} 项密钥，以后从本机 SQLite 读取"
                        )))
                    },
                );
            }

            Command::SaveAi => {
                let provider = app.value(crate::InputKey::AiProvider, cx);
                let old = ai::load_config(&app.lib).unwrap_or_default();
                let base_url = app.value(crate::InputKey::BaseUrl, cx);
                let old_provider = if old.provider.trim().is_empty() {
                    ai::PROVIDER_CUSTOM
                } else {
                    old.provider.as_str()
                };
                let provider_key = if provider.trim().is_empty() {
                    ai::PROVIDER_CUSTOM
                } else {
                    provider.as_str()
                };
                let same_service = old_provider == provider_key && old.base_url == base_url;
                let reasoning_effort = ai::normalize_reasoning_effort(
                    &app.value(crate::InputKey::AiReasoningEffort, cx),
                )?;
                let config = ai::Config {
                    provider: provider.clone(),
                    base_url,
                    model: app.value(crate::InputKey::Model, cx),
                    vision_model: app.value(crate::InputKey::VisionModel, cx),
                    local_model: old.local_model,
                    engine: old.engine,
                    asr_base_url: old.asr_base_url,
                    asr_model: old.asr_model,
                    reasoning_effort,
                    ..Default::default()
                };
                let key = app.value(crate::InputKey::ChatKey, cx);
                require_preset_key(app, &provider, &key)?;
                ensure!(
                    !key.trim().is_empty() || same_service,
                    "更换服务类型或地址后请重新输入 API Key"
                );
                app.begin("正在保存 AI 服务…", move |lib, _, _| {
                    ai::save_chat_preferences(&lib, config, &key)?;
                    let config = ai::load_config(&lib)?;
                    let location = if credentials::secure_mode(&lib)? {
                        "系统凭证库"
                    } else {
                        "本机 SQLite"
                    };
                    Ok(Outcome::AiSaved(
                        Box::new(config),
                        format!("AI 服务设置已保存，聊天与远端转写共用配置，密钥保存在{location}"),
                    ))
                });
            }

            Command::SaveTranscription => {
                let engine = app.value(crate::InputKey::Engine, cx);
                ensure!(
                    matches!(engine.as_str(), "local" | "compatible"),
                    "请选择本机或远端转写"
                );
                let mut config = ai::load_config(&app.lib).unwrap_or_default();
                config.engine = engine.clone();
                config.local_model = app.value(crate::InputKey::LocalModel, cx);
                if engine == "local" {
                    ensure!(!config.local_model.trim().is_empty(), "请选择本地转写模型");
                } else {
                    ensure!(
                        !config.base_url.trim().is_empty() && !config.model.trim().is_empty(),
                        "请先保存可用的 AI 服务地址和模型"
                    );
                    config.asr_base_url = config.base_url.clone();
                    config.asr_model = config.model.clone();
                    // Choosing shared remote transcription must not keep an
                    // independent legacy credential pointed at another service.
                    config.asr_credential_id.clear();
                    config.shared_key_source = Some(ai::CredentialSource::Chat);
                }
                app.lib
                    .set_setting("ai_config", &serde_json::to_string(&config)?)?;
                app.data.saved_ai = Some(config.clone());
                app.refresh_view_data();
                app.report_status(
                    FeedbackKind::Info,
                    if engine == "local" {
                        format!("本机转写已保存：{}", config.local_model)
                    } else {
                        format!(
                            "远端转写已保存：{} · {}",
                            config.asr_base_url, config.asr_model
                        )
                    },
                );
            }

            Command::UiLanguage(code) => {
                ensure!(matches!(code.as_str(), "zh" | "es"), "不支持的界面语言");
                app.lib
                    .set_setting(clarora_gpui::ui_language::SETTING, &code)?;
                app.set_ui_language(
                    if code == "es" { UiLang::Es } else { UiLang::Zh },
                    window,
                    cx,
                );
                app.report_status(
                    FeedbackKind::Info,
                    app.ui_lang
                        .text("界面语言已切换为中文", "Idioma cambiado a español")
                        .into(),
                );
                cx.notify();
            }

            Command::TranslationLang(code) => {
                ensure!(matches!(code.as_str(), "zh" | "es"), "不支持的翻译目标语言");
                app.lib
                    .set_setting(clarora_gpui::language::SETTING, &code)?;
                app.settings.target_lang = if code == "es" {
                    clarora_gpui::language::TargetLang::Es
                } else {
                    clarora_gpui::language::TargetLang::Zh
                };
                app.refresh();
                app.report_status(
                    FeedbackKind::Info,
                    if code == "es" {
                        "翻译与 AI 语言已切换为 Español".into()
                    } else {
                        "翻译与 AI 语言已切换为中文".into()
                    },
                );
            }

            Command::SaveDailyLimit => {
                let limit = app.value(crate::InputKey::DailyLimit, cx);
                let limit: usize = limit.parse().context("每日新卡上限无效")?;
                ensure!((1..=1000).contains(&limit), "每日新卡上限需为 1 至 1000");
                let mut db = app.lib.db()?;
                let tx = db.transaction()?;
                for key in ["new_cards_per_day", "daily_limit"] {
                    tx.execute(
                        "INSERT INTO app_settings(key,value) VALUES(?1,?2)
                         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                        rusqlite::params![key, limit.to_string()],
                    )?;
                }
                tx.commit()?;
                app.report_status(FeedbackKind::Info, format!("每日新卡上限已保存为 {limit}"));
            }

            Command::SaveSkillPromptConstraints => {
                let text = app.value(crate::InputKey::SkillPromptConstraints, cx);
                clarora_gpui::learning_skill_extract::save_constraints(&app.lib, &text)?;
                app.learning_skills.constraints_custom =
                    clarora_gpui::learning_skill_extract::is_custom_constraints(&app.lib);
                let stored = clarora_gpui::learning_skill_extract::load_constraints(&app.lib);
                app.set(crate::InputKey::SkillPromptConstraints, stored, window, cx);
                let ui = app.ui_lang;
                app.report_status(
                    FeedbackKind::Info,
                    if text.trim().is_empty() {
                        ui.text(
                            "已恢复默认 Skill 生成约束",
                            "Restricciones de Skill restauradas",
                        )
                        .into()
                    } else {
                        ui.text("Skill 生成约束已保存", "Restricciones de Skill guardadas")
                            .into()
                    },
                );
            }

            Command::ResetSkillPromptConstraints => {
                app.lib.set_setting(
                    clarora_gpui::learning_skill_extract::CONSTRAINTS_SETTING_KEY,
                    "",
                )?;
                app.learning_skills.constraints_custom =
                    clarora_gpui::learning_skill_extract::is_custom_constraints(&app.lib);
                app.set(
                    crate::InputKey::SkillPromptConstraints,
                    clarora_gpui::learning_skill_extract::DEFAULT_CONSTRAINTS,
                    window,
                    cx,
                );
                let ui = app.ui_lang;
                app.report_status(
                    FeedbackKind::Info,
                    ui.text(
                        "已恢复默认 Skill 生成约束",
                        "Restricciones de Skill restauradas",
                    )
                    .into(),
                );
            }

            Command::ToggleSaveAiProfile(open) => {
                // Pure UI: expanding never touches the active service or keychain.
                app.chatgpt.save_as_open = open;
                if open {
                    let provider = app.value(crate::InputKey::AiProvider, cx);
                    let model = app.value(crate::InputKey::Model, cx);
                    let suggested =
                        ai::suggest_profile_name(&provider, &model, &app.data.ai_profiles);
                    app.set(crate::InputKey::AiProfileName, suggested, window, cx);
                }
                cx.notify();
            }

            Command::SaveAiProfile => {
                ensure_ai_idle(app)?;
                let name = app.value(crate::InputKey::AiProfileName, cx);
                ensure!(!name.trim().is_empty(), "请先填写配置名称");
                let provider = app.value(crate::InputKey::AiProvider, cx);
                let old = ai::load_config(&app.lib).unwrap_or_default();
                let reasoning_effort = ai::normalize_reasoning_effort(
                    &app.value(crate::InputKey::AiReasoningEffort, cx),
                )?;
                let config = ai::Config {
                    provider: provider.clone(),
                    base_url: app.value(crate::InputKey::BaseUrl, cx),
                    model: app.value(crate::InputKey::Model, cx),
                    vision_model: app.value(crate::InputKey::VisionModel, cx),
                    local_model: old.local_model,
                    engine: old.engine,
                    asr_base_url: old.asr_base_url,
                    asr_model: old.asr_model,
                    reasoning_effort,
                    ..Default::default()
                };
                let key = app.value(crate::InputKey::ChatKey, cx);
                require_preset_key(app, &provider, &key)?;
                app.begin("正在保存并切换 AI 配置…", move |lib, _, _| {
                    let profile = ai::save_profile(&lib, &name, config, &key)?;
                    let location = if credentials::secure_mode(&lib)? {
                        "系统凭证库"
                    } else {
                        "本机 SQLite"
                    };
                    let message = format!("已保存并切换到“{}”，密钥保存在{location}", profile.name);
                    Ok(Outcome::AiSaved(Box::new(profile.config), message))
                });
            }

            Command::SelectAiProfile(id) => {
                ensure_ai_idle(app)?;
                let name = ai::list_profiles(&app.lib)?
                    .into_iter()
                    .find(|profile| profile.id == id)
                    .map(|profile| profile.name)
                    .unwrap_or_default();
                let config = ai::select_profile(&app.lib, &id)?;
                app.data.saved_ai = Some(config.clone());
                app.apply_ai_config(&config, window, cx);
                app.set(crate::InputKey::AiProfileName, name.clone(), window, cx);
                app.report_status(
                    FeedbackKind::Info,
                    if name.is_empty() {
                        "已切换 AI 配置".into()
                    } else {
                        format!("已切换到“{name}”")
                    },
                );
            }

            Command::PreviewUnreferencedVideoCache => {
                app.ensure_local_media_idle()?;
                let active = cache_in_use(app);
                let ui = app.ui_lang;
                app.begin_scoped(
                    TaskScope::Application,
                    ui.text("正在查找未引用的缓存…", "Buscando caché sin referencias…"),
                    move |lib, cancel, _| {
                        let entries = clarora_gpui::local_cache::preview_unreferenced_video(
                            &lib, &active, &cancel,
                        )?;
                        Ok(Outcome::UnreferencedVideoCache(entries))
                    },
                );
            }
            Command::PreviewMediaRelease => {
                let active = active_media(app);
                let storage = match media_storage(app) {
                    Ok(storage) => Some(storage),
                    Err(_) if app.lib.setting("storage_config")?.is_empty() => None,
                    Err(error) => return Err(error),
                };
                app.settings.media_release_preview = None;
                app.settings.media_release_details = false;
                app.begin_cloud("正在检查可释放空间…", move |lib, cancel, _| {
                    let plan = clarora_gpui::local_cache::preview(
                        &lib,
                        storage.as_ref(),
                        &active,
                        &cancel,
                    )
                    .context("暂时无法验证备份，本机文件已保留")?;
                    let released = clarora_gpui::local_cache::released(&lib)?;
                    Ok(Outcome::MediaReleasePreview(plan, released))
                });
            }
            Command::CancelMediaRelease => {
                app.settings.media_release_preview = None;
                app.settings.media_release_details = false;
            }
            Command::MediaReleaseDetails => {
                app.settings.media_release_details = !app.settings.media_release_details;
            }
            Command::ConfirmMediaRelease => {
                ensure!(
                    !app.tasks.cloud.is_running() && media_idle(app),
                    "请先完成当前媒体或云任务"
                );
                let plan = app
                    .settings
                    .media_release_preview
                    .take()
                    .context("请重新检查可释放空间")?;
                ensure!(plan.files() > 0, "没有可释放的副本");
                let storage = media_storage(app)?;
                app.begin_cloud(
                    "正在再次验证所选副本…",
                    move |lib, cancel, _| {
                        let verified =
                            clarora_gpui::local_cache::verify(&lib, &storage, plan, &cancel)
                                .context("暂时无法验证备份，本机文件已保留")?;
                        Ok(Outcome::MediaReleaseVerified(verified))
                    },
                );
            }
            Command::RestoreReleasedMedia(item) => {
                ensure!(media_idle(app), "请先完成当前媒体任务");
                let storage = media_storage(app)?;
                app.begin_cloud(
                    "正在从指定备份恢复本机副本…",
                    move |lib, cancel, _| {
                        clarora_gpui::local_cache::restore(&lib, &storage, &item, &cancel)?;
                        Ok(Outcome::MediaRestored(
                            item.name,
                            clarora_gpui::local_cache::released(&lib)?,
                        ))
                    },
                );
            }

            Command::ChatGpt(command) => app.handle_chatgpt(command, cx)?,

            Command::SaveStorage => {
                ensure!(
                    !app.tasks.cloud.is_running(),
                    "云任务正在使用当前存储，请完成或取消后再修改存储配置"
                );
                app.cloud.plan = None;
                app.cloud.versions.clear();
                app.cloud.status.clear();
                let config = backup::StorageConfig {
                    provider: app.value(crate::InputKey::Provider, cx),
                    endpoint: app.value(crate::InputKey::Endpoint, cx),
                    region: app.value(crate::InputKey::Region, cx),
                    bucket: app.value(crate::InputKey::Bucket, cx),
                    access_key_id: app.value(crate::InputKey::AccessKey, cx),
                    prefix: app.value(crate::InputKey::Prefix, cx),
                    path_style: app.value(crate::InputKey::PathStyle, cx) == "true",
                    credential_id: String::new(),
                };
                let key = app.value(crate::InputKey::SecretKey, cx);
                let token = app.value(crate::InputKey::SessionToken, cx);
                app.begin("正在保存存储凭证…", move |lib, _, _| {
                    backup::Storage::save(&lib, config, &key, &token)?;
                    Ok(Outcome::Message(format!(
                        "对象存储设置已保存，密钥保存在{}",
                        if credentials::secure_mode(&lib)? {
                            "系统凭证库"
                        } else {
                            "本机 SQLite"
                        }
                    )))
                });
            }

            Command::SaveStorageProfile => {
                ensure!(
                    !app.tasks.cloud.is_running(),
                    "云任务正在使用当前存储，请完成或取消后再修改存储配置"
                );
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "请先完成当前任务再保存存储配置"
                );
                let name = app.value(crate::InputKey::StorageProfileName, cx);
                let config = backup::StorageConfig {
                    provider: app.value(crate::InputKey::Provider, cx),
                    endpoint: app.value(crate::InputKey::Endpoint, cx),
                    region: app.value(crate::InputKey::Region, cx),
                    bucket: app.value(crate::InputKey::Bucket, cx),
                    access_key_id: app.value(crate::InputKey::AccessKey, cx),
                    prefix: app.value(crate::InputKey::Prefix, cx),
                    path_style: app.value(crate::InputKey::PathStyle, cx) == "true",
                    credential_id: String::new(),
                };
                let key = app.value(crate::InputKey::SecretKey, cx);
                let token = app.value(crate::InputKey::SessionToken, cx);
                app.cloud.plan = None;
                app.cloud.versions.clear();
                app.cloud.status.clear();
                app.begin("正在保存并切换存储配置…", move |lib, _, _| {
                    let profile = backup::Storage::save_profile(&lib, &name, config, &key, &token)?;
                    let location = if credentials::secure_mode(&lib)? {
                        "系统凭证库"
                    } else {
                        "本机 SQLite"
                    };
                    Ok(Outcome::Message(format!(
                        "已保存并切换到“{}”，密钥保存在{location}",
                        profile.name
                    )))
                });
            }

            Command::SelectStorageProfile(id) => {
                ensure!(
                    !app.tasks.cloud.is_running(),
                    "云任务正在使用当前存储，请完成或取消后再切换存储配置"
                );
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "请先完成当前任务再切换存储配置"
                );
                let (profiles, _) = backup::profiles(&app.lib)?;
                let profile = profiles
                    .into_iter()
                    .find(|profile| profile.id == id)
                    .context("存储配置不存在，请刷新后重试")?;
                backup::select_profile(&app.lib, &id)?;
                app.apply_storage_config(&profile.config, Some(&profile.name), window, cx);
                app.data.active_storage_profile = profile.id.clone();
                app.cloud.plan = None;
                app.cloud.versions.clear();
                app.cloud.status.clear();
                app.report_status(
                    FeedbackKind::Info,
                    format!(
                        "已切换存储配置为“{}”；新同步、备份与恢复会使用这份配置",
                        profile.name
                    ),
                );
            }

            Command::RenameStorageProfile => {
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "请先完成当前任务再重命名存储配置"
                );
                let id = app.data.active_storage_profile.clone();
                ensure!(!id.is_empty(), "请先选择一个存储配置");
                let name = app.value(crate::InputKey::StorageProfileName, cx);
                let profile = backup::Storage::rename_profile(&app.lib, &id, &name)?;
                app.report_status(
                    FeedbackKind::Info,
                    format!("存储配置已重命名为“{}”", profile.name),
                );
            }

            Command::DeleteStorageProfile(id) => {
                ensure!(
                    !app.tasks.cloud.is_running(),
                    "云任务正在使用当前存储，请完成或取消后再删除存储配置"
                );
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "请先完成当前任务再删除存储配置"
                );
                let profile = app
                    .data
                    .storage_profiles
                    .iter()
                    .find(|profile| profile.id == id)
                    .cloned()
                    .context("存储配置不存在，请刷新后重试")?;
                let ui = app.ui_lang;
                let view = cx.entity().downgrade();
                window.open_alert_dialog(cx, move |dialog, window, cx| {
                    let view = view.clone();
                    let id = id.clone();
                    dialog
                        .title(ui.text("删除这个存储配置？", "¿Eliminar esta configuración de almacenamiento?"))
                        .confirm()
                        .w((window.viewport_size().width - px(32.)).min(px(480.)))
                        .button_props(
                            DialogButtonProps::default()
                                .cancel_text(ui.text("取消", "Cancelar"))
                                .ok_text(ui.text("确认删除", "Confirmar eliminación"))
                                .ok_variant(ButtonVariant::Danger),
                        )
                        .child(div().text_sm().child(format!("{} {}", ui.text("配置：", "Configuración:"), profile.name)))
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(
                                    ui.text("只会删除本机配置和未共享的密钥；云端的备份文件不会被删除。", "Se eliminarán la configuración local y las claves de uso exclusivo. Se conservarán las copias de la nube."),
                                ),
                        )
                        .on_ok(move |_, window, cx| {
                            let _ = view.update(cx, |this, cx| {
                                match backup::Storage::delete_profile(&this.lib, &id) {
                                    Ok(()) => {
                                        this.cloud.plan = None;
                                        this.cloud.versions.clear();
                                        this.cloud.status.clear();
                                        if let Ok((profiles, active)) = backup::profiles(&this.lib)
                                            && let Some(next) =
                                                profiles.iter().find(|profile| profile.id == active)
                                        {
                                            this.apply_storage_config(
                                                &next.config,
                                                Some(&next.name),
                                                window,
                                                cx,
                                            );
                                        }
                                        this.refresh_view_data();
                                        this.report_status(
                                            FeedbackKind::Info,
                                            "已删除存储配置并切换到剩余配置".into(),
                                        );
                                    }
                                    Err(error) => this.report_status(
                                        FeedbackKind::Error,
                                        format!("删除存储配置失败：{error:#}"),
                                    ),
                                }
                                cx.notify();
                            });
                            true
                        })
                });
            }

            Command::SelectModel(model) => {
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "请先完成或取消当前任务再切换模型"
                );
                let config =
                    ai::select_local_model(&app.lib, &model).context("无法保存模型选择")?;
                app.set(crate::InputKey::LocalModel, model, window, cx);
                app.set(crate::InputKey::Engine, "local", window, cx);
                app.data.saved_ai = Some(config);
                app.refresh_view_data();
            }

            Command::Models(model) => {
                app.begin_model_download(model_controller::Request::Asr(model))?;
            }

            Command::Theme => {
                app.dark = !app.dark;
                Theme::change(
                    if app.dark {
                        ThemeMode::Dark
                    } else {
                        ThemeMode::Light
                    },
                    Some(window),
                    cx,
                );
                design::apply(cx);
            }
        }
        Ok(())
    }
}

fn ensure_ai_idle(app: &AppView) -> Result<()> {
    ensure!(
        !app.chat.running
            && !app.tasks.foreground.is_running()
            && !app.tasks.audio_subtitles.lane.is_running()
            && app.tasks.video_job.is_none()
            && !app.chatgpt.busy(),
        "请先完成或取消正在使用 AI 的任务，再保存或切换配置"
    );
    Ok(())
}

fn require_preset_key(app: &AppView, provider: &str, key: &str) -> Result<()> {
    if matches!(provider, ai::PROVIDER_OPENCODE_GO | ai::PROVIDER_DEEPSEEK) && key.is_empty() {
        let saved = ai::load_config(&app.lib)?;
        ensure!(
            saved.provider == provider,
            "首次使用{}请填写 API Key",
            ai::provider_label(provider)
        );
    }
    Ok(())
}

// Completion policy belongs to this domain: cancellation may race a durable commit.
pub(super) enum Completed {
    CredentialMode(bool),
    AiSaved(Box<ai::Config>, String),
    BackupEstimated(
        clarora_gpui::backup::BackupEstimate,
        clarora_gpui::backup::BackupEstimate,
    ),
    BackupEstimateFailed(String),
}
impl Completed {
    pub(super) fn apply(
        self,
        app: &mut AppView,
        context: &mut Completion,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) {
        match self {
            Completed::BackupEstimateFailed(error) => {
                app.settings.backup_estimate_loading = false;
                app.settings.backup_estimate_error = Some(error);
            }
            Completed::BackupEstimated(light, full) => {
                app.settings.backup_estimate_loading = false;
                if context.cancelled {
                    // Keep the previous result; cancellation is not an error.
                    app.settings.backup_estimate_error = None;
                    app.report_status(FeedbackKind::Info, "备份大小估算已取消".into());
                } else {
                    app.settings.backup_estimate = Some((light, full));
                    app.settings.backup_estimate_error = None;
                }
            }
            Completed::CredentialMode(enabled) => {
                app.settings.secure_credentials = enabled;
                app.report_status(
                    FeedbackKind::Info,
                    if enabled {
                        "密钥安全模式已开启，现有本机密钥已迁入系统凭证库"
                    } else {
                        "密钥安全模式已关闭。已有钥匙串密钥可重新输入保存，或主动导入一次"
                    }
                    .into(),
                );
            }
            Completed::AiSaved(config, message) => {
                // Saving ends the inline "save as" flow, whichever button started it.
                app.chatgpt.save_as_open = false;
                // The badge reads saved metadata only. Refresh both the local
                // snapshot and the form so a just-saved key immediately shows
                // its masked tail instead of the previous service state.
                app.apply_ai_config(&config, window, cx);
                app.data.saved_ai = Some(*config);
                app.refresh_view_data();
                app.report_status(FeedbackKind::Info, message);
            }
        }
    }
}

fn media_storage(app: &AppView) -> Result<backup::Storage> {
    #[cfg(feature = "probes")]
    if let Some(fixture) = app.tasks.backup_fixture {
        return backup::Storage::loopback_fixture(fixture);
    }
    backup::Storage::load(&app.lib)
}

fn active_media(app: &AppView) -> Vec<PathBuf> {
    let mut paths: Vec<_> = app.media.session.path.iter().cloned().collect();
    paths.extend(app.recorded.iter().cloned());
    let preload = app.media.preloader.snapshot().path;
    if !preload.is_empty() {
        paths.push(PathBuf::from(preload));
    }
    if let Some(pending) = &app.video.pending_start {
        paths.push(pending.path.clone());
    }
    paths
}

pub(crate) fn cache_in_use(app: &AppView) -> Vec<PathBuf> {
    let mut paths = active_media(app);
    paths.extend(app.video.path.iter().cloned());
    if let Some(series) = &app.video.series {
        paths.extend(series.parts.iter().filter_map(|part| part.path.clone()));
    }
    let playing = app.media.player.snapshot().path;
    if !playing.is_empty() {
        paths.push(PathBuf::from(playing));
    }
    paths
}

pub(crate) fn media_idle(app: &AppView) -> bool {
    !app.tasks.foreground.is_running()
        && app.tasks.video_job.is_none()
        && !app.tasks.audio_subtitles.lane.is_running()
        && app.audio.waveform_rx.is_none()
        && app.recording.is_none()
}

pub(super) fn finish_media_release(
    app: &mut AppView,
    verified: clarora_gpui::local_cache::VerifiedRelease,
) {
    let result = (|| -> Result<_> {
        ensure!(media_idle(app), "媒体任务正在使用本机文件，请重新检查");
        clarora_gpui::local_cache::release(
            &app.lib,
            &media_storage(app)?,
            verified,
            &active_media(app),
        )
    })();
    match result {
        Ok(result) => {
            app.settings.released_media =
                clarora_gpui::local_cache::released(&app.lib).unwrap_or_default();
            let size = clarora_gpui::local_cache::format_bytes(result.bytes);
            let message = match app.ui_lang {
                UiLang::Zh => format!(
                    "已释放 {size} · {} 个文件，跳过 {} 个文件",
                    result.files, result.skipped
                ),
                UiLang::Es => format!(
                    "{size} liberados · {} archivos, {} omitidos",
                    result.files, result.skipped
                ),
            };
            if result.files == 0 && result.skipped > 0 {
                app.report_status(FeedbackKind::Error, app.ui_lang.text(
                    "本机文件已保留。备份、文件或使用状态已变化，请重新检查。",
                    "Se conservaron los archivos. Cambió la copia o el estado local. Vuelve a comprobarlo.",
                ).into());
            } else {
                app.report_status(FeedbackKind::Info, message);
            }
        }
        Err(error) => app.report_status(FeedbackKind::Error, error.to_string()),
    }
}
