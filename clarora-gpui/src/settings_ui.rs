//! Settings render cached configuration, model and runtime status.
use super::*;

impl AppView {
    pub(super) fn settings_view(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let mut content = div().flex().flex_col().gap_5().w_full();
        content = content.child(self.chatgpt_settings(cx));
        content = content.child(panel(cx)
            .child(div().text_lg().child(self.ui_lang.text("悬浮窗", "Ventana flotante")))
            .child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child(ui.text("在桌面显示置顶小窗口，随时查看专注计时、当前任务进度和最近一次任务结果。快捷键 Cmd/Ctrl+Shift+I。", "Muestra una ventana sobre el escritorio con el temporizador, el progreso y el último resultado. Atajo Cmd/Ctrl+Mayús+I.")))
            .child(self.button("settings-floating-window", ui.text("显示 / 隐藏悬浮窗", "Mostrar u ocultar ventana flotante"), Action::FloatingWindow, cx)));
        let mut runtime = panel(cx)
            .child(
                div()
                    .text_lg()
                    .child(self.ui_lang.text("运行环境", "Entorno de ejecución")),
            )
            .child(if self.settings.runtime.packaged {
                ui.text(
                    "正在使用安装包内运行库",
                    "Usando las bibliotecas de la aplicación",
                )
            } else {
                ui.text(
                    "开发模式：使用本机运行库",
                    "Modo de desarrollo con bibliotecas locales",
                )
            })
            .child(
                self.button(
                    "runtime-refresh",
                    ui.text("重新检查", "Volver a comprobar"),
                    Action::Refresh,
                    cx,
                )
                .outline(),
            );
        for component in &self.settings.runtime.components {
            runtime = runtime.child(
                div()
                    .text_sm()
                    .text_color(if component.passed {
                        cx.theme().foreground
                    } else {
                        cx.theme().danger
                    })
                    .child(format!(
                        "{} {} · {}",
                        if component.passed {
                            "✓"
                        } else {
                            ui.text("缺少", "Falta")
                        },
                        component.name,
                        component
                            .path
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| component.detail.clone())
                    )),
            );
        }
        content = content.child(runtime);
        let translation_lang = self
            .lib
            .setting("translation_target_lang")
            .unwrap_or_else(|_| "zh".into());
        content = content.child(
            panel(cx)
                .child(self.ui_lang.text(
                    "本机资料、学习与外观",
                    "Datos locales, estudio y apariencia",
                ))
                .child(self.lib.root.to_string_lossy().to_string())
                .child(self.button("theme", ui.text("切换深浅主题", "Cambiar entre tema claro y oscuro"), Action::Theme, cx))
                .child(
                    div().text_lg().child(
                        self.ui_lang
                            .text("翻译与 AI 语言", "Idioma de traducción e IA"),
                    ),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(ui.text("切换到 Español 后，英文原文会翻译成西班牙语；已有字幕不会被覆盖。", "El ajuste se aplica a las nuevas traducciones de subtítulos y respuestas de IA.")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            self.button(
                                "translation-lang-zh",
                                "中文 (简体)",
                                Action::TranslationLang("zh".into()),
                                cx,
                            )
                            .outline()
                            .selected(translation_lang == "zh"),
                        )
                        .child(
                            self.button(
                                "translation-lang-es",
                                "Español",
                                Action::TranslationLang("es".into()),
                                cx,
                            )
                            .outline()
                            .selected(translation_lang == "es"),
                        ),
                )
                .child(
                    div()
                        .text_lg()
                        .child(self.ui_lang.text("界面语言", "Idioma de la interfaz")),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(ui.text("只改变应用界面语言，不改变字幕翻译目标语言。", "Puedes elegir el idioma de las traducciones por separado.")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            self.button(
                                "ui-lang-zh",
                                "中文 (简体)",
                                Action::UiLanguage("zh".into()),
                                cx,
                            )
                            .outline()
                            .selected(self.ui_lang == clarora_gpui::ui_language::UiLang::Zh),
                        )
                        .child(
                            self.button(
                                "ui-lang-es",
                                "Español",
                                Action::UiLanguage("es".into()),
                                cx,
                            )
                            .outline()
                            .selected(self.ui_lang == clarora_gpui::ui_language::UiLang::Es),
                        ),
                )
                .child(self.field(crate::InputKey::DailyLimit, ui.text("每日新卡上限", "Límite diario de tarjetas nuevas")))
                .child(
                    self.button(
                        "save-daily-limit",
                        ui.text("保存每日上限", "Guardar límite diario"),
                        Action::SaveDailyLimit,
                        cx,
                    )
                    .outline(),
                ),
        );
        let cloud_busy = self.tasks.cloud.is_running();
        let mut media = panel(cx)
            .child(div().text_lg().child(ui.text("本地音视频存储", "Almacenamiento local de audio y vídeo")))
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(ui.text(
                "释放已验证可从备份恢复的本机媒体副本。",
                "Libera copias locales verificadas que puedes recuperar desde una copia de seguridad.",
            )));
        if let Some(plan) = &self.settings.media_release_preview {
            let size = clarora_gpui::local_cache::format_bytes(plan.bytes());
            let summary = if plan.files() == 0 && plan.retained.is_empty() {
                ui.text("没有本机媒体文件", "No hay archivos multimedia locales")
                    .to_owned()
            } else if plan.files() == 0 {
                ui.text("没有可释放的副本", "No hay copias disponibles para liberar")
                    .to_owned()
            } else {
                match ui {
                    UiLang::Zh => format!("可释放 {size} · {} 个文件", plan.files()),
                    UiLang::Es => format!("Se pueden liberar {size} · {} archivos", plan.files()),
                }
            };
            media = media.child(div().text_sm().child(summary));
            let retained = plan.retained.len();
            if retained > 0 {
                media = media.child(div().text_sm().child(match ui {
                    UiLang::Zh => format!("将保留 {retained} 个文件"),
                    UiLang::Es => format!("Se conservan {retained} archivos"),
                }));
            }
            if self.settings.media_release_details || (plan.files() == 0 && retained <= 5) {
                for item in plan.eligible() {
                    media = media.child(div().text_sm().child(format!(
                        "{} · {} · {}",
                        item.name,
                        item.size_label(),
                        item.date
                    )));
                }
                for (name, reason) in &plan.retained {
                    let reason = match *reason {
                        "unowned" => ui.text(
                            "本机文件缺少可验证的资料库引用",
                            "Sin referencia verificable en la biblioteca",
                        ),
                        "changed" => {
                            ui.text("当前版本尚未备份", "La versión actual no está respaldada")
                        }
                        "unbacked" => ui.text(
                            "当前文件尚无可核验的备份",
                            "Sin copia verificable del archivo actual",
                        ),
                        "configure" => ui.text(
                            "请先配置存储并备份",
                            "Configura el almacenamiento y crea una copia",
                        ),
                        "link" => ui.text("备份仅保存链接", "La copia solo incluye el enlace"),
                        "cannot-pin" => ui.text(
                            "当前存储无法锁定备份版本",
                            "El almacenamiento no permite bloquear la copia",
                        ),
                        "unverified" => {
                            ui.text("暂时无法验证备份", "No se pudo comprobar la copia")
                        }
                        _ => ui.text("受保护或使用中", "Protegido o en uso"),
                    };
                    media = media.child(div().text_sm().child(format!("{name} · {reason}")));
                }
            }
            let mut actions = div().flex().gap_2().flex_wrap();
            if plan.files() > 0 {
                let label = match ui {
                    UiLang::Zh => format!("释放 {size}"),
                    UiLang::Es => format!("Liberar {size}"),
                };
                actions = actions.child(
                    self.button("release-media", label, Action::ConfirmMediaRelease, cx)
                        .primary()
                        .disabled(cloud_busy),
                );
            }
            if plan.files() + retained > 0 {
                actions = actions.child(
                    self.button(
                        "release-details",
                        ui.text("详情", "Detalles"),
                        Action::MediaReleaseDetails,
                        cx,
                    )
                    .outline(),
                );
            }
            media = media.child(
                actions.child(
                    self.button(
                        "release-back",
                        ui.text("返回", "Volver"),
                        Action::CancelMediaRelease,
                        cx,
                    )
                    .outline(),
                ),
            );
        } else {
            media = media.child(
                self.button(
                    "preview-media-release",
                    ui.text("检查可释放空间", "Comprobar espacio disponible"),
                    Action::PreviewMediaRelease,
                    cx,
                )
                .outline()
                .disabled(cloud_busy),
            );
        }
        media = media.child(
            self.button(
                "preview-unreferenced-video-cache",
                ui.text(
                    "清理未引用的视频缓存",
                    "Limpiar caché de vídeo sin referencias",
                ),
                Action::PreviewUnreferencedVideoCache,
                cx,
            )
            .outline()
            .disabled(cloud_busy || !domains::media_idle(self)),
        );
        for (index, item) in self.settings.released_media.iter().enumerate() {
            media = media.child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .child(format!("{} · {}", item.name, item.date)),
                    )
                    .child(
                        self.button(
                            format!("restore-local-media-{index}"),
                            ui.text("从备份恢复", "Recuperar desde la copia"),
                            Action::RestoreReleasedMedia(item.clone()),
                            cx,
                        )
                        .outline()
                        .disabled(cloud_busy),
                    ),
            );
        }
        content = content.child(media);
        let credential_locked = self.tasks.foreground.is_running()
            || self.tasks.video_job.is_some()
            || self.tasks.audio_subtitles.lane.is_running()
            || self.chat.running
            || self.chatgpt.busy();
        content=content.child(panel(cx)
                    .child(div().text_lg().child(self.ui_lang.text("密钥存储", "Almacenamiento de claves")))
                    .child(Switch::new("credential-security-mode")
                        .label(ui.text("使用系统凭证库保护密钥", "Proteger las claves con el almacén del sistema"))
                        .checked(self.settings.secure_credentials)
                        .disabled(credential_locked)
                        .on_click(cx.listener(|this,checked:&bool,window,cx|this.handle(Action::CredentialMode(*checked),window,cx))))
                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child(ui.text("默认关闭：API 密钥及 ChatGPT 登录加密密钥保存到本机 SQLite，不访问钥匙串。主动开启后使用系统凭证库，系统可能要求授权。", "De forma predeterminada las claves de API y las claves de cifrado de ChatGPT se guardan en SQLite. Si cambias al almacén del sistema, puede que se solicite permiso.")))
                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child(ui.text("SQLite 中的密钥未额外加密。ChatGPT 登录凭证另行加密保存。应用导出的资料备份不包含这些凭证和密钥。", "Las claves de SQLite se guardan sin cifrado adicional. Las credenciales de ChatGPT se cifran por separado. Las copias excluyen las claves y credenciales.")))
                    .when(!self.settings.secure_credentials && self.data.needs_legacy_import,|v|v
                        .child(div().text_sm().child(ui.text("旧密钥还在钥匙串中。可重新输入后保存，或主动导入一次。", "Hay claves antiguas en el llavero. Puedes volver a introducirlas o importarlas.")))
                        .child(self.button("import-legacy-credentials",ui.text("导入旧钥匙串密钥（可能需一次授权）", "Importar claves antiguas del llavero"),Action::ImportLegacyCredentials,cx)
                            .disabled(credential_locked))));
        // The catalog reflects the saved configuration, without accessing credentials.
        let saved_ai = self.data.saved_ai.as_ref();
        let active_model = saved_ai
            .filter(|c| c.engine == "local")
            .map(|c| c.local_model.as_str());
        let selection_summary = match saved_ai {
            Some(c) if c.engine == "local" => match ui {
                UiLang::Zh => format!("当前生效：本地模型 {}", c.local_model),
                UiLang::Es => format!("Modelo local activo: {}", c.local_model),
            },
            Some(_) => ui
                .text("当前生效：远端转写 API", "API de transcripción activa")
                .into(),
            None => ui
                .text(
                    "无法读取已保存的模型设置",
                    "No se pudieron cargar los ajustes del modelo",
                )
                .into(),
        };
        let mut models = panel(cx)
                    .child(div().text_lg().child(self.ui_lang.text("语音转写与本地模型", "Transcripción y modelos locales")))
                    .child(ui.text("用于音频、视频字幕及跟读转写。下载后可离线识别；聊天与图片识字仍使用 API。", "Transcribe audio, vídeo y grabaciones. Los modelos descargados funcionan sin conexión. El chat y el OCR usan la API."))
                    .child(ui.text("中文视频请选择多语言 Whisper 或 SenseVoice；.en 仅英语。体积为下载量，不是运行内存。", "Para chino, usa Whisper multilingüe o SenseVoice. Los modelos .en son para inglés. El tamaño indicado corresponde a la descarga."))
                    .child(ui.text("已下载的模型，点击「选用」后立即生效。", "Al seleccionar un modelo descargado, se activa de inmediato."))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(selection_summary))
                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child(ui.text("手动修改转写引擎或模型 ID 时，请在下方保存。", "Guarda los cambios si editas el motor o el ID del modelo.")))
                    .child(self.field(crate::InputKey::Engine, ui.text("转写引擎：local = 本机；compatible = 远端 API", "Motor de transcripción (local o compatible con una API remota)")))
                    .child(self.field(crate::InputKey::LocalModel, ui.text("本地语音模型 ID", "ID del modelo de voz local")));
        if let Some(progress) = &self.tasks.models.progress {
            models = models.child(
                div()
                    .p_4()
                    .rounded_lg()
                    .bg(cx.theme().accent)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(ui.text(
                        "模型下载进度（当前文件）",
                        "Descarga del modelo (archivo actual)",
                    )))
                    .child(div().text_sm().child(progress.label()))
                    .when_some(progress.percent(), |v, p| {
                        v.child(
                            Progress::new("settings-model-progress")
                                .value(p)
                                .bg(cx.theme().primary),
                        )
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(match ui {
                                UiLang::Zh => format!("下载源：{}", progress.source),
                                UiLang::Es => format!("Origen de la descarga: {}", progress.source),
                            }),
                    )
                    .child(
                        self.button(
                            "cancel-model",
                            ui.text("取消下载", "Cancelar descarga"),
                            Action::CancelModel,
                            cx,
                        )
                        .disabled(
                            self.tasks
                                .models
                                .notice
                                .as_ref()
                                .is_some_and(|n| n.state == TaskState::Cancelling),
                        ),
                    ),
            );
        }
        for spec in ai::LOCAL_MODELS {
            let (model, name, details) = (spec.id, spec.name, spec.details);
            let present = self.data.asr_models.contains(model);
            let active = active_model == Some(model);
            models = models.child(
                div()
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(if active {
                        cx.theme().primary
                    } else {
                        cx.theme().border
                    })
                    .when(active, |v| v.bg(cx.theme().accent))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .when(active, |v| {
                        v.child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().primary)
                                .child(ui.text("✓ 当前生效", "✓ Activo")),
                        )
                    })
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(format!("{name}  [{model}]")),
                    )
                    .child(div().text_sm().child(details))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                self.button(
                                    format!("model-{model}"),
                                    if present {
                                        ui.text("文件已下载", "Archivo descargado")
                                    } else {
                                        ui.text("下载模型", "Descargar modelo")
                                    },
                                    Action::Models(model.into()),
                                    cx,
                                )
                                .disabled(present || self.tasks.models.lane.is_running()),
                            )
                            .child(
                                self.button(
                                    format!("select-model-{model}"),
                                    if active {
                                        ui.text("使用中", "Activo")
                                    } else {
                                        ui.text("选用", "Seleccionar")
                                    },
                                    Action::SelectModel(model.into()),
                                    cx,
                                )
                                .selected(active)
                                .disabled(!present || self.tasks.foreground.is_running() || active),
                            ),
                    ),
            );
        }
        models = models
                    .child(ui.text("运行要求：FFmpeg；Whisper 需 clarora-asr 或 whisper-cli，SenseVoice 需 clarora-asr + sherpa-onnx。下载模型不会安装推理程序。", "Se requiere FFmpeg. Whisper necesita clarora-asr o whisper-cli. SenseVoice necesita clarora-asr y sherpa-onnx. Instala el motor de inferencia por separado."))
                    .child(ui.text("本机已实测 Whisper tiny.en；其余模型尚未完成真实推理验收。详细来源、文件路径和安装方法见项目说明文档。 ", "Whisper tiny.en se ha probado localmente. Consulta la documentación para ver el origen, las rutas y la instalación de los modelos."))
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(
                        ui.text("「保存转写设置」只写入本区选择；AI 服务请在上方对应区域保存。", "Guarda el motor de transcripción aquí y el servicio de IA en su sección."),
                    ))
                    .child(
                        self.button(
                            "save-transcription-settings",
                            ui.text("保存转写设置", "Guardar ajustes de transcripción"),
                            Action::SaveTranscription,
                            cx,
                        )
                        .primary()
                        .disabled(self.tasks.foreground.is_running()),
                    );
        content = content.child(models);

        content = content.child(
            panel(cx)
                .child(div().text_lg().child(self.ui_lang.text("同步与备份", "Sincronización y copias")))
                .child(div().text_sm().text_color(cx.theme().muted_foreground)
                    .child(ui.text("使用云备份需要先填写你自己的存储服务信息。仅在本机保存备份时，直接点击「导出本机备份 ZIP」即可，无需配置以下项目。", "Configura tu servicio de almacenamiento para usar copias en la nube. Puedes exportar un ZIP local directamente.")))
                .child(div().text_sm().text_color(cx.theme().muted_foreground)
                    .child(ui.text("默认轻量备份：可重新下载的在线视频只保存来源，字幕、播放进度、点位、问答和独立片段照常备份。本地导入、来源不明或需要临时凭证的视频保留原文件。完整备份同时包含本机视频原件。", "La copia ligera guarda enlaces de vídeos descargables, además de subtítulos, progreso, marcadores, preguntas y fragmentos. Conserva los archivos importados y los vídeos con origen desconocido o credenciales temporales. La copia completa incluye todos los vídeos.")))
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(ui.text("备份范围", "Contenido de la copia")))
                .child(div().flex().flex_wrap().gap_2()
                    .child(self.button("backup-scope-light", ui.text("轻量备份", "Copia ligera"), Action::BackupScope(false), cx)
                        .selected(self.settings.backup_scope == clarora_gpui::backup::BackupScope::Light)
                        .disabled(self.tasks.foreground.is_running() || self.tasks.cloud.is_running()))
                    .child(self.button("backup-scope-full", ui.text("完整备份", "Copia completa"), Action::BackupScope(true), cx)
                        .selected(self.settings.backup_scope == clarora_gpui::backup::BackupScope::Full)
                        .disabled(self.tasks.foreground.is_running() || self.tasks.cloud.is_running())))
                .child(div().text_sm().text_color(cx.theme().muted_foreground).child(backup_estimate_label(self)))
                .child(
                    div().flex().gap_2().child(
                        self.button("backup-estimate", ui.text("估算备份大小", "Estimar tamaño de la copia"), Action::BackupEstimate, cx)
                            .outline()
                            .disabled(
                                self.tasks.foreground.is_running()
                                    || self.tasks.cloud.is_running()
                                    || self.settings.backup_estimate_loading,
                            ),
                    ),
                )
                .when(!self.data.storage_profiles.is_empty(), |panel| {
                    let busy = self.tasks.foreground.is_running() || self.tasks.cloud.is_running();
                    let count = self.data.storage_profiles.len();
                    let mut chips = div().flex().items_center().gap_2().flex_wrap();
                    for profile in &self.data.storage_profiles {
                        let active = profile.id == self.data.active_storage_profile;
                        let name = backup::display_storage_profile_name(profile);
                        chips = chips.child(
                            self.button(
                                format!("storage-profile-{}", profile.id),
                                format!(
                                    "{}{}",
                                    if active { "✓ " } else { "" },
                                    crate::ui::chip_label(&name)
                                ),
                                Action::SelectStorageProfile(profile.id.clone()),
                                cx,
                            )
                            .tooltip(name)
                            .outline()
                            .small()
                            .selected(active)
                            .disabled(busy),
                        );
                    }
                    let title = match ui {
                        UiLang::Zh if count > 1 => format!("已保存存储（{count}）"),
                        UiLang::Zh => "已保存存储".into(),
                        UiLang::Es if count > 1 => format!("Almacenamiento guardado ({count})"),
                        UiLang::Es => "Almacenamiento guardado".into(),
                    };
                    let mut header = div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(title),
                        );
                    if let Some(profile) = self
                        .data
                        .storage_profiles
                        .iter()
                        .find(|profile| profile.id == self.data.active_storage_profile)
                    {
                        let display_name = backup::display_storage_profile_name(profile);
                        header = header.child(self.surface_menu(
                            "storage-profile-manage",
                            ui.text("管理 ▾", "Gestionar ▾").into(),
                            vec![(
                                match ui {
                                    UiLang::Zh => format!("删除“{display_name}”…"),
                                    UiLang::Es => format!("Eliminar «{display_name}»…"),
                                },
                                Action::DeleteStorageProfile(profile.id.clone()),
                                false,
                                busy,
                            )],
                            cx,
                        ));
                    }
                    panel.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(header)
                            .child(chips),
                    )
                })
                .child(self.field(crate::InputKey::StorageProfileName, ui.text("配置名称（重命名或另存为时使用）", "Nombre para renombrar o guardar como nueva configuración")))
                .child(self.field(crate::InputKey::Provider, ui.text("存储类型 s3 / oss", "Tipo de almacenamiento (s3 u oss)")))
                .child(self.field(crate::InputKey::Endpoint, "Endpoint"))
                .child(self.field(crate::InputKey::Region, "Region"))
                .child(self.field(crate::InputKey::Bucket, "Bucket"))
                .child(self.field(crate::InputKey::AccessKey, "Access Key ID"))
                .child(self.field(crate::InputKey::SecretKey, "Secret Access Key"))
                .child(self.field(crate::InputKey::SessionToken, ui.text("Session Token（可选）", "Token de sesión (opcional)")))
                .child(self.field(crate::InputKey::Prefix, ui.text("资料库前缀", "Prefijo de la biblioteca")))
                .child(self.field(crate::InputKey::PathStyle, ui.text("S3 路径模式 true / false", "S3 path-style (true o false)")))
                .child(div().text_xs().text_color(cx.theme().muted_foreground)
                    .child(ui.text("阿里云 OSS：存储类型选 oss，Endpoint 填 https://oss-cn-hangzhou.aliyuncs.com，Region 填 cn-hangzhou（不是 auto 或 oss-cn-hangzhou），Bucket 单独填写。", "Para Alibaba Cloud OSS, elige oss, escribe https://oss-cn-hangzhou.aliyuncs.com como endpoint y cn-hangzhou como región. Indica el bucket por separado.")))
                .child(div().text_xs().text_color(cx.theme().muted_foreground)
                    .child(ui.text("「保存当前配置」更新正在使用的存储，密钥留空则沿用已保存的密钥；「另存为新配置」会再存一份并立即切换；「重命名当前配置」使用上方配置名称。", "Al guardar, los campos de claves vacíos conservan sus valores. Puedes crear otra configuración o cambiar el nombre de la actual.")))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            self.button("save-storage", ui.text("保存当前配置", "Guardar configuración actual"), Action::SaveStorage, cx)
                                .primary()
                                .disabled(
                                    self.tasks.foreground.is_running()
                                        || self.tasks.cloud.is_running(),
                                ),
                        )
                        .child(
                            self.button(
                                "save-storage-profile",
                                ui.text("另存为新配置", "Guardar como nueva configuración"),
                                Action::SaveStorageProfile,
                                cx,
                            )
                            .outline()
                            .disabled(
                                self.tasks.foreground.is_running() || self.tasks.cloud.is_running(),
                            ),
                        )
                        .child(
                            self.button(
                                "rename-storage-profile",
                                ui.text("重命名当前配置", "Cambiar nombre de la configuración"),
                                Action::RenameStorageProfile,
                                cx,
                            )
                            .outline()
                            .disabled(
                                self.tasks.foreground.is_running()
                                    || self.tasks.cloud.is_running()
                                    || self.data.active_storage_profile.is_empty(),
                            ),
                        )
                        .child(
                            self.button("test-storage", ui.text("测试连接", "Probar conexión"), Action::TestStorage, cx)
                                .outline()
                                .disabled(self.tasks.foreground.is_running()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            self.button("cloud-backup", ui.text("备份本机资料", "Crear copia de los datos locales"), Action::CloudBackup, cx)
                                .disabled(self.tasks.foreground.is_running()),
                        )
                        .child(
                            self.button("cloud-list", ui.text("读取备份版本", "Buscar versiones de copia"), Action::CloudList, cx)
                                .disabled(self.tasks.foreground.is_running()),
                        ),
                ),
        );
        content = content.child(panel(cx).child(self.cloud_sync_settings(cx)));
        for (i, version) in self.cloud.versions.iter().enumerate() {
            let created = chrono::DateTime::parse_from_rfc3339(&version.created_at)
                .map(|d| {
                    d.with_timezone(&chrono::Local)
                        .format("%Y-%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_else(|_| ui.text("未知时间", "Fecha desconocida").into());
            content = content.child(
                self.button(
                    format!("restore-{i}"),
                    {
                        let kind = if matches!(version.format_version, 3 | 4) {
                            ui.text("增量备份", "Copia incremental")
                        } else {
                            ui.text("旧版备份", "Copia antigua")
                        };
                        match ui {
                            UiLang::Zh => format!("恢复合并 · {created} · {kind}"),
                            UiLang::Es => format!("Restaurar y combinar · {created} · {kind}"),
                        }
                    },
                    Action::CloudRestore(version.key.clone()),
                    cx,
                )
                .disabled(self.tasks.foreground.is_running()),
            );
        }
        content = content.child(
            div()
                .flex()
                .gap_2()
                .child(self.button(
                    "local-backup",
                    ui.text("导出本机备份 ZIP", "Exportar copia ZIP local"),
                    Action::Pick("backup".into()),
                    cx,
                ))
                .child(self.button(
                    "local-restore",
                    ui.text("导入并合并 ZIP", "Importar y combinar ZIP"),
                    Action::Pick("restore".into()),
                    cx,
                )),
        );
        content.into_any_element()
    }
}
fn backup_estimate_label(app: &AppView) -> String {
    let ui = app.ui_lang;
    if app.settings.backup_estimate_loading {
        return ui
            .text("正在估算备份大小…", "Estimando tamaño de la copia…")
            .into();
    }
    if let Some(error) = &app.settings.backup_estimate_error {
        return match ui {
            UiLang::Zh => format!("暂时无法估算：{error}"),
            UiLang::Es => format!("No se pudo estimar el tamaño: {error}"),
        };
    }
    match &app.settings.backup_estimate {
        Some((light, full)) => match ui { UiLang::Zh => format!("上次估算（资料变化后请重新估算）：轻量 {} · {} 个来源仅保存链接；完整 {} · {} 个来源仅保存链接。",
            backup_size(light.bytes),
            light.link_only,
            backup_size(full.bytes),
            full.link_only
        ), UiLang::Es => format!("Última estimación: ligera {}, {} enlaces. Completa {}, {} enlaces. Vuelve a calcularla si cambian los datos.",
            backup_size(light.bytes),
            light.link_only,
            backup_size(full.bytes),
            full.link_only
        ) },
        None => ui.text("尚未估算：点击「估算备份大小」查看两种范围的原始附件量与仅链接来源数。", "Estima el tamaño para comparar el volumen de archivos y el número de enlaces en cada tipo de copia.").into(),
    }
}
fn backup_size(bytes: u64) -> String {
    const MIB: f64 = 1024. * 1024.;
    const GIB: f64 = 1024. * 1024. * 1024.;
    if bytes as f64 >= GIB {
        format!("{:.1} GiB", bytes as f64 / GIB)
    } else if bytes as f64 >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB)
    } else {
        format!("{} KiB", bytes.div_ceil(1024))
    }
}
