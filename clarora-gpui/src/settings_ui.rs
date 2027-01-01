//! Task-oriented settings page: in-page sections, grouped cards and cached status.
use super::*;
use crate::app_state::{SettingsDisclosure, SettingsTab};

impl AppView {
    pub(super) fn settings_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let available = (f32::from(window.viewport_size().width)
            - if self.navigation_open { 224. } else { 0. }
            - if self.assistant_embedded {
                self.assistant_width
            } else {
                0.
            }
            - 32.)
            .max(0.);
        let compact = available < 940.;
        let active_tab = self.settings.active_tab;
        let mut content = div()
            .flex()
            .flex_col()
            .gap_4()
            .w_full()
            .max_w(px(840.))
            .min_w_0();
        let mut tabs = div()
            .flex()
            .items_center()
            .gap_2()
            .flex_wrap()
            .pb_2()
            .border_b_1()
            .border_color(cx.theme().border);
        for tab in SettingsTab::ALL {
            let mut label = settings_tab_label(ui, tab).to_string();
            if tab == SettingsTab::Transcription && self.tasks.models.progress.is_some() {
                label.push_str(ui.text(" · 下载中", " · Descargando"));
            }
            if tab == SettingsTab::System
                && (self.settings.runtime.components.iter().any(|c| !c.passed)
                    || (!self.settings.secure_credentials && self.data.needs_legacy_import))
            {
                label.push_str(ui.text(" · 待处理", " · Pendiente"));
            }
            tabs = tabs.child(
                self.button(
                    format!("settings-tab-{}", tab.key()),
                    label,
                    Action::SettingsTab(tab),
                    cx,
                )
                .outline()
                .selected(active_tab == tab),
            );
        }
        content = content.child(tabs).child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(settings_tab_subtitle(ui, active_tab)),
        );
        let body = match active_tab {
            SettingsTab::General => self.settings_general_tab(cx, compact),
            SettingsTab::Ai => self.settings_ai_tab(cx, compact),
            SettingsTab::Dictionary => self.settings_dictionary_tab(cx, compact),
            SettingsTab::Transcription => self.settings_transcription_tab(cx, compact),
            SettingsTab::Backup => self.settings_backup_tab(cx, compact),
            SettingsTab::System => self.settings_system_tab(cx, compact),
        };
        content.child(body).into_any_element()
    }

    fn settings_general_tab(&self, cx: &mut Context<Self>, compact: bool) -> AnyElement {
        let ui = self.ui_lang;
        let translation_lang = self
            .lib
            .setting("translation_target_lang")
            .unwrap_or_else(|_| "zh".into());
        let language_card = panel(cx)
            .child(settings_card_header(
                cx,
                ui.text("外观与语言", "Apariencia e idioma"),
                ui.text(
                    "界面语言、翻译目标与深浅主题",
                    "Idioma de la interfaz, traducción y tema",
                ),
                None,
            ))
            .child(settings_row(
                cx,
                compact,
                ui.text("界面语言", "Idioma de la interfaz"),
                ui.text(
                    "仅改变应用界面文字，不改变字幕翻译目标语言。",
                    "Solo cambia el idioma de la interfaz, no el de las traducciones.",
                ),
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
                        .selected(self.ui_lang == UiLang::Zh),
                    )
                    .child(
                        self.button("ui-lang-es", "Español", Action::UiLanguage("es".into()), cx)
                            .outline()
                            .selected(self.ui_lang == UiLang::Es),
                    )
                    .into_any_element(),
            ))
            .child(settings_row(
                cx,
                compact,
                ui.text("翻译与 AI 语言", "Idioma de traducción e IA"),
                ui.text(
                    "用于新生成的字幕翻译与 AI 回复，不覆盖已有字幕。",
                    "Se aplica a las nuevas traducciones de subtítulos y respuestas de IA.",
                ),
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
                    )
                    .into_any_element(),
            ))
            .child(settings_row(
                cx,
                compact,
                ui.text("深浅主题", "Tema claro y oscuro"),
                match ui {
                    UiLang::Zh => {
                        if self.dark {
                            "当前：深色主题。切换后立即生效。"
                        } else {
                            "当前：浅色主题。切换后立即生效。"
                        }
                    }
                    UiLang::Es => {
                        if self.dark {
                            "Actual: tema oscuro. Se aplica al instante."
                        } else {
                            "Actual: tema claro. Se aplica al instante."
                        }
                    }
                },
                self.button(
                    "theme",
                    ui.text("切换深浅主题", "Cambiar entre tema claro y oscuro"),
                    Action::Theme,
                    cx,
                )
                .outline()
                .into_any_element(),
            ));
        let daily_input = div()
            .when(compact, |v| v.w_full())
            .when(!compact, |v| v.w(px(150.)))
            .child(self.inputs.render(crate::InputKey::DailyLimit));
        let daily_control = div()
            .flex()
            .items_center()
            .gap_2()
            .when(compact, |v| v.w_full().flex_wrap())
            .child(daily_input)
            .child(
                self.button(
                    "save-daily-limit",
                    ui.text("保存每日上限", "Guardar límite diario"),
                    Action::SaveDailyLimit,
                    cx,
                )
                .primary(),
            )
            .into_any_element();
        let study_card = panel(cx)
            .child(settings_card_header(
                cx,
                ui.text("学习与桌面", "Estudio y escritorio"),
                ui.text(
                    "每日学习量与桌面悬浮窗",
                    "Límite diario y ventana flotante",
                ),
                None,
            ))
            .child(settings_row(
                cx,
                compact,
                ui.text(
                    "每日新卡上限",
                    "Límite diario de tarjetas nuevas",
                ),
                ui.text(
                    "范围 1–1000，用于每日复习队列。",
                    "Rango de 1 a 1000 para la cola diaria de repaso.",
                ),
                daily_control,
            ))
            .child(settings_row(
                cx,
                compact,
                ui.text("桌面悬浮窗", "Ventana flotante"),
                ui.text(
                    "在桌面显示置顶小窗口，查看专注计时、当前任务进度和最近一次任务结果。快捷键 Cmd/Ctrl+Shift+I。",
                    "Muestra una ventana sobre el escritorio con el temporizador, el progreso y el último resultado. Atajo Cmd/Ctrl+Mayús+I.",
                ),
                self.button(
                    "settings-floating-window",
                    ui.text(
                        "显示 / 隐藏悬浮窗",
                        "Mostrar u ocultar ventana flotante",
                    ),
                    Action::FloatingWindow,
                    cx,
                )
                .outline()
                .into_any_element(),
            ));
        div()
            .flex()
            .flex_col()
            .gap_4()
            .w_full()
            .min_w_0()
            .child(language_card)
            .child(study_card)
            .into_any_element()
    }

    fn settings_dictionary_tab(&self, cx: &mut Context<Self>, compact: bool) -> AnyElement {
        let ui = self.ui_lang;
        let mut card = panel(cx).child(settings_card_header(
            cx,
            ui.text("本地词典", "Diccionario local"),
            ui.text(
                "从本机 MDict 词典文件夹查词",
                "Consulta palabras desde una carpeta MDict local",
            ),
            None,
        ));
        match &self.dictionary.info {
            Some(info) => {
                let available = info.available();
                let resource = if info.mdd_path.as_ref().is_some_and(|path| path.is_file()) {
                    ui.text("含 MDD 插图", "con ilustraciones MDD")
                } else {
                    ui.text("仅文字词条", "solo texto")
                };
                let description = match ui {
                    UiLang::Zh => format!(
                        "《{}》 · {} 条词目 · {} · {}",
                        info.name,
                        info.entry_count,
                        resource,
                        info.mdx_path.display()
                    ),
                    UiLang::Es => format!(
                        "«{}» · {} entradas · {} · {}",
                        info.name,
                        info.entry_count,
                        resource,
                        info.mdx_path.display()
                    ),
                };
                let controls = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        self.button(
                            "dictionary-import",
                            ui.text("更换词典…", "Cambiar diccionario…"),
                            Action::Pick("dictionary".into()),
                            cx,
                        )
                        .outline(),
                    )
                    .child(
                        self.button(
                            "dictionary-remove",
                            ui.text("移除词典", "Quitar diccionario"),
                            Action::DictionaryRemove,
                            cx,
                        )
                        .outline(),
                    )
                    .into_any_element();
                card = card.child(settings_row(
                    cx,
                    compact,
                    ui.text("已导入词典", "Diccionario importado"),
                    &description,
                    controls,
                ));
                if !available {
                    card = card.child(
                        div()
                            .pt_2()
                            .text_sm()
                            .text_color(cx.theme().danger)
                            .whitespace_normal()
                            .child(ui.text(
                                "找不到词典文件。请确认原文件夹仍在原位置，或点击「更换词典…」重新导入。",
                                "No se encuentra el archivo del diccionario. Comprueba la carpeta original o vuelve a importarlo.",
                            )),
                    );
                }
            }
            None => {
                let control = self
                    .button(
                        "dictionary-import",
                        ui.text("导入词典文件夹…", "Importar carpeta de diccionario…"),
                        Action::Pick("dictionary".into()),
                        cx,
                    )
                    .primary()
                    .into_any_element();
                card = card.child(settings_row(
                    cx,
                    compact,
                    ui.text("未导入词典", "Sin diccionario"),
                    ui.text(
                        "选择一个包含单个 .mdx 文件的词典文件夹，例如 MDict 词典目录；同目录的 .mdd 会用来自动显示词条插图。支持未加密的 MDict 2.x 词典。",
                        "Elige una carpeta con un archivo .mdx (por ejemplo, un diccionario MDict). Un .mdd junto a él aporta las ilustraciones. Se admite MDict 2.x sin cifrar.",
                    ),
                    control,
                ));
            }
        }
        if let Some(error) = &self.dictionary.error {
            card = card.child(
                div()
                    .pt_2()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .whitespace_normal()
                    .child(error.clone()),
            );
        }
        card.child(
            div()
                .pt_3()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .whitespace_normal()
                .child(ui.text(
                    "使用方式：在音频、视频字幕或闪卡中划选英文单词或短语，点击浮动操作条上的「查词典」。词典只在本机按需读取，不复制文件、不上传，也不随资料备份或云同步；换电脑后需重新导入。",
                    "Uso: selecciona una palabra o frase en audio, vídeo o tarjetas y pulsa «Diccionario» en la barra flotante. El diccionario se lee localmente; no se copia, no se sube y no se incluye en copias ni sincronización. En otro equipo tendrás que importarlo de nuevo.",
                )),
        )
        .into_any_element()
    }

    fn settings_ai_tab(&self, cx: &mut Context<Self>, compact: bool) -> AnyElement {
        let ui = self.ui_lang;
        let default_summary = match clarora_gpui::prompt_templates::default_template(
            &self.assistant.templates,
            ui,
            self.settings.target_lang,
        ) {
            Some(template) => {
                let name = template.effective_name(ui, self.settings.target_lang);
                match ui {
                    UiLang::Zh => format!("当前划词默认：{name}（点「问 AI」自动填入，确认后发送）"),
                    UiLang::Es => format!(
                        "Predeterminada actual: {name} (se rellena al preguntar con selección; envío manual)"
                    ),
                }
            }
            None => ui
                .text(
                    "当前划词默认：未设置（点「问 AI」保持空白问题框，可随时点快捷模板）",
                    "Sin plantilla predeterminada: al preguntar con selección el cuadro queda vacío; puedes usar las plantillas rápidas.",
                )
                .to_string(),
        };
        let templates_card = panel(cx).child(settings_row(
            cx,
            compact,
            ui.text("提示词模板", "Plantillas de instrucciones"),
            &default_summary,
            self.button(
                "settings-manage-templates",
                ui.text("管理模板 →", "Gestionar plantillas →"),
                Action::AssistantTemplatesOpen,
                cx,
            )
            .outline()
            .small()
            .into_any_element(),
        ));
        let constraints_card = panel(cx)
            .child(settings_card_header(
                cx,
                ui.text("Skill 生成提示词约束", "Restricciones para generar Skills"),
                ui.text(
                    "修改提炼 Skill 时发给 AI 的精简与内容要求；JSON 字段及固定上限仍由程序校验。",
                    "Ajusta las instrucciones de brevedad y contenido al extraer Skills; el formato JSON y los límites fijos siguen validándose.",
                ),
                None,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(self.inputs.render(crate::InputKey::SkillPromptConstraints))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text(
                                "可自定义风格、重点和措辞；程序只保留宽安全上限（标题 64 / 用法 500 / 最多 5 条例句 / 最多 8 个写法 / 合计 1600 字符）。最多 2000 字符。",
                                "Puedes ajustar estilo, enfoque y redacción; la aplicación solo aplica límites de seguridad amplios (título 64 / uso 500 / hasta 5 ejemplos / hasta 8 patrones / 1600 caracteres en total). Máximo 2000 caracteres.",
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                self.button(
                                    "save-skill-prompt-constraints",
                                    ui.text("保存约束", "Guardar restricciones"),
                                    Action::SaveSkillPromptConstraints,
                                    cx,
                                )
                                .primary()
                                .small(),
                            )
                            .child(
                                self.button(
                                    "reset-skill-prompt-constraints",
                                    ui.text("恢复默认", "Restaurar predeterminadas"),
                                    Action::ResetSkillPromptConstraints,
                                    cx,
                                )
                                .outline()
                                .small(),
                            ),
                    ),
            );
        let guide = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .flex_wrap()
            .p_4()
            .rounded_2xl()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "登录凭证加密保存于本机，不进入资料备份；密钥存储模式与旧钥匙串导入在「本机与安全」分区。",
                        "Las credenciales se cifran localmente y no se incluyen en las copias; el modo de almacén de claves está en «Equipo y seguridad».",
                    )),
            )
            .child(
                self.button(
                    "settings-jump-system",
                    ui.text("前往密钥存储 →", "Ir a almacenamiento de claves →"),
                    Action::SettingsTab(SettingsTab::System),
                    cx,
                )
                .outline()
                .small(),
            );
        div()
            .flex()
            .flex_col()
            .gap_4()
            .w_full()
            .min_w_0()
            .child(self.chatgpt_settings(cx))
            .child(templates_card)
            .child(constraints_card)
            .child(guide)
            .into_any_element()
    }

    fn settings_transcription_tab(&self, cx: &mut Context<Self>, compact: bool) -> AnyElement {
        let ui = self.ui_lang;
        let muted = cx.theme().muted_foreground;
        // The catalog reflects the saved configuration, without accessing credentials.
        let saved_ai = self.data.saved_ai.as_ref();
        let active_model = saved_ai
            .filter(|c| c.engine == "local")
            .map(|c| c.local_model.as_str());
        let selection_summary: String = match saved_ai {
            Some(c) if c.engine == "local" => match ui {
                UiLang::Zh => format!("✓ 本地模型：{}", c.local_model),
                UiLang::Es => format!("✓ Modelo local: {}", c.local_model),
            },
            Some(_) => ui
                .text("✓ 远端转写 API", "✓ API de transcripción remota")
                .into(),
            None => ui
                .text(
                    "无法读取已保存的模型设置",
                    "No se pudieron cargar los ajustes del modelo",
                )
                .into(),
        };
        let status_badge = settings_badge(cx, selection_summary, saved_ai.is_none());
        let mut mode_card = panel(cx)
            .child(settings_card_header(
                cx,
                ui.text("语音转写", "Transcripción"),
                ui.text(
                    "用于音频、视频字幕及跟读转写；聊天与 OCR 仍由「AI 服务」驱动。",
                    "Se usa para audio, subtítulos de vídeo y práctica oral; el chat y el OCR siguen usando «Servicio de IA».",
                ),
                Some(status_badge.into_any_element()),
            ))
            .child(div().text_xs().text_color(muted).child(ui.text(
                "本地模式：在下方模型目录点击「选用」即立即生效，无需额外保存。",
                "Modo local: pulsa «Seleccionar» en el modelo descargado para activarlo de inmediato.",
            )))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(div().text_xs().text_color(muted).child(ui.text(
                        "远端模式：复用「AI 服务」已保存的 API 地址与模型。",
                        "Modo remoto: reutiliza la URL y el modelo guardados en «Servicio de IA».",
                    )))
                    .child(
                        self.button(
                            "settings-jump-ai",
                            ui.text("查看 AI 服务 →", "Ver servicio de IA →"),
                            Action::SettingsTab(SettingsTab::Ai),
                            cx,
                        )
                        .outline()
                        .small(),
                    ),
            );
        if let Some(progress) = &self.tasks.models.progress {
            mode_card = mode_card.child(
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
                                UiLang::Es => {
                                    format!("Origen de la descarga: {}", progress.source)
                                }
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
        let mut grid = div().flex().flex_wrap().gap_3().w_full();
        if compact {
            grid = grid.flex_col();
        }
        for spec in ai::LOCAL_MODELS {
            let (model, name, details) = (spec.id, spec.name, spec.details);
            let present = self.data.asr_models.contains(model);
            let active = active_model == Some(model);
            let mut card = div()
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
                .gap_2()
                .when(compact, |v| v.w_full())
                .when(!compact, |v| v.flex_1().min_w(px(280.)))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("{name}  [{model}]")),
                        )
                        .when(active, |v| {
                            v.child(settings_badge(cx, ui.text("✓ 使用中", "✓ Activo"), false))
                        })
                        .when(present && !active, |v| {
                            v.child(settings_badge(cx, ui.text("已下载", "Descargado"), false))
                        }),
                )
                .child(div().text_xs().text_color(muted).child(details));
            if present {
                if !active {
                    card = card.child(
                        div().flex().gap_2().child(
                            self.button(
                                format!("select-model-{model}"),
                                ui.text("选用", "Seleccionar"),
                                Action::SelectModel(model.into()),
                                cx,
                            )
                            .primary()
                            .disabled(self.tasks.foreground.is_running()),
                        ),
                    );
                }
            } else {
                card = card.child(
                    div().flex().gap_2().child(
                        self.button(
                            format!("model-{model}"),
                            ui.text("下载模型", "Descargar modelo"),
                            Action::Models(model.into()),
                            cx,
                        )
                        .outline()
                        .disabled(self.tasks.models.lane.is_running()),
                    ),
                );
            }
            grid = grid.child(card);
        }
        let auto_advanced = saved_ai.is_some_and(|c| {
            c.engine == "compatible"
                || !ai::LOCAL_MODELS.iter().any(|spec| spec.id == c.local_model)
        });
        let advanced_open = self
            .settings
            .transcription_advanced_open
            .unwrap_or(auto_advanced);
        let help_open = self.settings.transcription_help_open;
        let models_card = panel(cx)
            .child(settings_card_header(
                cx,
                ui.text("本地离线模型", "Modelos locales sin conexión"),
                ui.text(
                    "中文视频选多语言 Whisper 或 SenseVoice；.en 仅英语；体积为下载大小。",
                    "Para chino usa Whisper multilingüe o SenseVoice; los modelos .en son para inglés. El tamaño indicado es el de descarga.",
                ),
                None,
            ))
            .child(grid)
            .child(div().border_t_1().border_color(cx.theme().border).pt_3().flex().flex_col().gap_2()
                .child(
                    self.button(
                        "settings-toggle-transcription-advanced",
                        match (ui, advanced_open) {
                            (UiLang::Zh, true) => "收起手动指定引擎 / 远端转写 ▴",
                            (UiLang::Zh, false) => "手动指定引擎 / 远端转写 ▾",
                            (UiLang::Es, true) => "Ocultar motor manual / API remota ▴",
                            (UiLang::Es, false) => "Motor manual / API remota ▾",
                        },
                        Action::SettingsToggle(SettingsDisclosure::TranscriptionAdvanced),
                        cx,
                    )
                    .outline()
                    .small()
                    .aria_expanded(advanced_open),
                )
                .when(advanced_open, |v| {
                    let form = div().flex().flex_col().gap_3().border_t_1().border_color(cx.theme().border).pt_3()
                        .child(
                            div()
                                .flex()
                                .gap_3()
                                .flex_wrap()
                                .w_full()
                                .when(compact, |row| row.flex_col())
                                .child(self.settings_form_cell(
                                    crate::InputKey::Engine,
                                    ui.text(
                                        "转写引擎：local = 本机；compatible = 远端 API",
                                        "Motor de transcripción (local o compatible con una API remota)",
                                    ),
                                    compact,
                                ))
                                .child(self.settings_form_cell(
                                    crate::InputKey::LocalModel,
                                    ui.text("本地语音模型 ID", "ID del modelo de voz local"),
                                    compact,
                                )),
                        )
                        .child(div().text_xs().text_color(muted).child(ui.text(
                            "保存转写设置只写入本区选择；AI 服务请在「AI 服务」分区保存。",
                            "Guarda el motor de transcripción aquí y el servicio de IA en su sección.",
                        )))
                        .child(
                            self.button(
                                "save-transcription-settings",
                                ui.text(
                                    "保存转写设置",
                                    "Guardar ajustes de transcripción",
                                ),
                                Action::SaveTranscription,
                                cx,
                            )
                            .primary()
                            .disabled(self.tasks.foreground.is_running()),
                        );
                    v.child(form)
                })
                .child(
                    self.button(
                        "settings-toggle-transcription-help",
                        match (ui, help_open) {
                            (UiLang::Zh, true) => "收起运行要求与兼容说明 ▴",
                            (UiLang::Zh, false) => "运行要求与兼容说明 ▾",
                            (UiLang::Es, true) => "Ocultar requisitos y compatibilidad ▴",
                            (UiLang::Es, false) => "Requisitos y compatibilidad ▾",
                        },
                        Action::SettingsToggle(SettingsDisclosure::TranscriptionHelp),
                        cx,
                    )
                    .outline()
                    .small()
                    .aria_expanded(help_open),
                )
                .when(help_open, |v| v
                    .child(div().text_xs().text_color(muted).child(ui.text(
                        "运行要求：FFmpeg；Whisper 需 clarora-asr 或 whisper-cli，SenseVoice 需 clarora-asr + sherpa-onnx。下载模型不会安装推理程序。",
                        "Se requiere FFmpeg. Whisper necesita clarora-asr o whisper-cli. SenseVoice necesita clarora-asr y sherpa-onnx. Instala el motor de inferencia por separado.",
                    )))
                    .child(div().text_xs().text_color(muted).child(ui.text(
                        "本机已实测 Whisper tiny.en；其余模型尚未完成真实推理验收。详细来源、文件路径和安装方法见项目说明文档。",
                        "Whisper tiny.en se ha probado localmente. Consulta la documentación para ver el origen, las rutas y la instalación de los modelos.",
                    )))));
        div()
            .flex()
            .flex_col()
            .gap_4()
            .w_full()
            .min_w_0()
            .child(mode_card)
            .child(models_card)
            .into_any_element()
    }

    fn settings_backup_tab(&self, cx: &mut Context<Self>, compact: bool) -> AnyElement {
        let ui = self.ui_lang;
        let muted = cx.theme().muted_foreground;
        let busy = self.tasks.foreground.is_running();
        let cloud_busy = self.tasks.cloud.is_running();
        let storage_form_open = self
            .settings
            .storage_form_open
            .unwrap_or(self.data.storage_profiles.is_empty());
        let active_profile = self
            .data
            .storage_profiles
            .iter()
            .find(|profile| profile.id == self.data.active_storage_profile);
        let storage_badge = match active_profile {
            Some(profile) => {
                let provider = if profile.config.provider.eq_ignore_ascii_case("oss") {
                    "OSS"
                } else {
                    "S3"
                };
                let name = backup::display_storage_profile_name(profile);
                let label = if name.starts_with(provider) {
                    name
                } else {
                    format!("{provider} · {name}")
                };
                settings_badge(cx, crate::ui::chip_label(&label), false)
            }
            None => settings_badge(
                cx,
                ui.text("未配置云存储", "Sin almacenamiento en la nube"),
                true,
            ),
        };
        let scope_now = match (ui, self.settings.backup_scope) {
            (UiLang::Zh, clarora_gpui::backup::BackupScope::Light) => "轻量备份",
            (UiLang::Zh, clarora_gpui::backup::BackupScope::Full) => "完整备份",
            (UiLang::Es, clarora_gpui::backup::BackupScope::Light) => "copia ligera",
            (UiLang::Es, clarora_gpui::backup::BackupScope::Full) => "copia completa",
        };
        let local_card = panel(cx)
            .child(settings_card_header(
                cx,
                ui.text("本机备份（ZIP）", "Copia local (ZIP)"),
                ui.text(
                    "无需配置云存储，直接导出或导入本机资料包；遵循下方所选备份范围。",
                    "Sin almacenamiento en la nube: exporta o importa un paquete local; usa el alcance elegido abajo.",
                ),
                None,
            ))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        self.button(
                            "local-backup",
                            ui.text("导出本机备份 ZIP", "Exportar copia ZIP local"),
                            Action::Pick("backup".into()),
                            cx,
                        )
                        .outline(),
                    )
                    .child(
                        self.button(
                            "local-restore",
                            ui.text("导入并合并 ZIP", "Importar y combinar ZIP"),
                            Action::Pick("restore".into()),
                            cx,
                        )
                        .outline(),
                    ),
            )
            .child(div().text_xs().text_color(muted).child(match ui {
                UiLang::Zh => format!("当前导出范围：{scope_now}。"),
                UiLang::Es => format!("Alcance actual de exportación: {scope_now}."),
            }));
        let mut cloud_card = panel(cx)
            .child(settings_card_header(
                cx,
                ui.text("云同步与备份", "Sincronización y copias en la nube"),
                ui.text(
                    "同步资料、创建快照备份并恢复云端版本",
                    "Sincroniza datos, crea copias y restaura versiones de la nube",
                ),
                Some(storage_badge.into_any_element()),
            ))
            .child(self.cloud_sync_primary(cx, storage_form_open))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        self.button(
                            "cloud-backup",
                            ui.text("备份本机资料", "Crear copia de los datos locales"),
                            Action::CloudBackup,
                            cx,
                        )
                        .outline()
                        .disabled(busy),
                    )
                    .child(
                        self.button(
                            "cloud-list",
                            ui.text("读取备份版本", "Buscar versiones de copia"),
                            Action::CloudList,
                            cx,
                        )
                        .outline()
                        .disabled(busy),
                    ),
            )
            .child(settings_divider(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(ui.text("备份范围与大小估算", "Alcance y tamaño de la copia")),
                    )
                    .child(div().text_xs().text_color(muted).child(ui.text(
                        "轻量备份仅保存可重下在线视频的来源链接；完整备份包含全部本机视频原件。",
                        "La copia ligera solo guarda enlaces de vídeos descargables; la completa incluye todos los vídeos locales.",
                    )))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                self.button(
                                    "backup-scope-light",
                                    ui.text("轻量备份", "Copia ligera"),
                                    Action::BackupScope(false),
                                    cx,
                                )
                                .outline()
                                .selected(
                                    self.settings.backup_scope
                                        == clarora_gpui::backup::BackupScope::Light,
                                )
                                .disabled(busy || cloud_busy),
                            )
                            .child(
                                self.button(
                                    "backup-scope-full",
                                    ui.text("完整备份", "Copia completa"),
                                    Action::BackupScope(true),
                                    cx,
                                )
                                .outline()
                                .selected(
                                    self.settings.backup_scope
                                        == clarora_gpui::backup::BackupScope::Full,
                                )
                                .disabled(busy || cloud_busy),
                            )
                            .child(
                                self.button(
                                    "backup-estimate",
                                    ui.text("估算备份大小", "Estimar tamaño de la copia"),
                                    Action::BackupEstimate,
                                    cx,
                                )
                                .outline()
                                .disabled(
                                    busy
                                        || cloud_busy
                                        || self.settings.backup_estimate_loading,
                                ),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(backup_estimate_label(self)),
                    ),
            );
        if !self.cloud.versions.is_empty() {
            let mut versions = div().flex().flex_col().gap_2().child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(match ui {
                        UiLang::Zh => format!("云端版本（{}）", self.cloud.versions.len()),
                        UiLang::Es => {
                            format!("Versiones en la nube ({})", self.cloud.versions.len())
                        }
                    }),
            );
            for (i, version) in self.cloud.versions.iter().enumerate() {
                let created = chrono::DateTime::parse_from_rfc3339(&version.created_at)
                    .map(|d| {
                        d.with_timezone(&chrono::Local)
                            .format("%Y-%m-%d %H:%M")
                            .to_string()
                    })
                    .unwrap_or_else(|_| ui.text("未知时间", "Fecha desconocida").into());
                let kind = if matches!(version.format_version, 3 | 4) {
                    ui.text("增量备份", "Copia incremental")
                } else {
                    ui.text("旧版备份", "Copia antigua")
                };
                versions = versions.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .flex_wrap()
                        .child(div().text_sm().child(format!("{created} · {kind}")))
                        .child(
                            self.button(
                                format!("restore-{i}"),
                                ui.text("恢复合并", "Restaurar y combinar"),
                                Action::CloudRestore(version.key.clone()),
                                cx,
                            )
                            .outline()
                            .small()
                            .disabled(busy),
                        ),
                );
            }
            cloud_card = cloud_card.child(settings_divider(cx)).child(versions);
        }
        let protocol_open = self.settings.backup_protocol_open;
        cloud_card = cloud_card
            .child(settings_divider(cx))
            .child(
                self.button(
                    "settings-toggle-backup-protocol",
                    match (ui, protocol_open) {
                        (UiLang::Zh, true) => "收起同步与恢复说明 ▴",
                        (UiLang::Zh, false) => "同步与恢复说明 ▾",
                        (UiLang::Es, true) => "Ocultar detalles de sincronización ▴",
                        (UiLang::Es, false) => "Detalles de sincronización ▾",
                    },
                    Action::SettingsToggle(SettingsDisclosure::BackupProtocol),
                    cx,
                )
                .outline()
                .small()
                .aria_expanded(protocol_open),
            )
            .when(protocol_open, |v| {
                v.child(div().flex().flex_col().gap_2()
                    .child(div().text_xs().text_color(muted).child(ui.text(
                        "新版备份按内容分块去重，重试会复用已完成分块；恢复前校验完整内容。同步按每条资料的最后修改时间处理覆盖和删除。",
                        "Las copias reutilizan bloques existentes y verifican su integridad antes de restaurar. La sincronización aplica cambios y eliminaciones según la última fecha de modificación.",
                    )))
                    .child(div().text_xs().text_color(muted).child(ui.text(
                        "自动同步默认关闭；开启后在页面空闲且未编辑文字时运行，切换模块后任务继续。修改时间相同则按设备标识和序号稳定决定。",
                        "La sincronización automática se ejecuta en reposo y continúa al cambiar de pantalla. Si coinciden las fechas de modificación, usa el identificador y el orden del dispositivo.",
                    )))
                    .child(div().text_xs().text_color(muted).child(ui.text(
                        "首次同步前的旧资料没有修改记录，以初始版本合并；启用后持续记录离线修改。新版去重、同步与清理需要支持条件写入的 S3／R2；OSS 继续使用兼容备份。",
                        "La primera sincronización combina los datos anteriores como versión inicial. Después se registran los cambios sin conexión. S3 y R2 requieren escrituras condicionales para deduplicar, sincronizar y limpiar. OSS usa copias compatibles.",
                    ))))
            });
        let count = self.data.storage_profiles.len();
        let mut storage_header_right = div().flex().items_center().gap_2().flex_wrap();
        if let Some(profile) = active_profile {
            let display_name = backup::display_storage_profile_name(profile);
            storage_header_right = storage_header_right.child(self.surface_menu(
                "storage-profile-manage",
                ui.text("管理 ▾", "Gestionar ▾").into(),
                vec![(
                    match ui {
                        UiLang::Zh => format!("删除“{display_name}”…"),
                        UiLang::Es => format!("Eliminar «{display_name}»…"),
                    },
                    Action::DeleteStorageProfile(profile.id.clone()),
                    false,
                    busy || cloud_busy,
                )],
                cx,
            ));
        }
        storage_header_right = storage_header_right.child(
            self.button(
                "settings-toggle-storage-form",
                match (ui, storage_form_open) {
                    (UiLang::Zh, true) => "收起连接参数 ▴",
                    (UiLang::Zh, false) => "编辑连接参数 ▾",
                    (UiLang::Es, true) => "Ocultar conexión ▴",
                    (UiLang::Es, false) => "Editar conexión ▾",
                },
                Action::SettingsToggle(SettingsDisclosure::StorageForm),
                cx,
            )
            .outline()
            .small()
            .aria_expanded(storage_form_open),
        );
        let mut storage_card = panel(cx).child(settings_card_header(
            cx,
            ui.text("云存储配置（S3 / OSS）", "Almacenamiento en la nube (S3 / OSS)"),
            ui.text(
                "配置你自己的 S3 / OSS 服务与路径；方案可切换、重命名或另存。",
                "Configura tu servicio S3 / OSS y su ruta; puedes cambiar, renombrar o duplicar perfiles.",
            ),
            Some(storage_header_right.into_any_element()),
        ));
        if !self.data.storage_profiles.is_empty() {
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
                    .disabled(busy || cloud_busy),
                );
            }
            let title = match ui {
                UiLang::Zh if count > 1 => format!("已保存存储（{count}）"),
                UiLang::Zh => "已保存存储".into(),
                UiLang::Es if count > 1 => format!("Almacenamiento guardado ({count})"),
                UiLang::Es => "Almacenamiento guardado".into(),
            };
            storage_card = storage_card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_xs().text_color(muted).child(title))
                    .child(chips),
            );
        }
        if storage_form_open {
            let provider_input = self.value(crate::InputKey::Provider, cx);
            let oss_active = provider_input.trim().eq_ignore_ascii_case("oss");
            let save_disabled = busy || cloud_busy;
            let form = div()
                .flex()
                .flex_col()
                .gap_3()
                .border_t_1()
                .border_color(cx.theme().border)
                .pt_3()
                .child(settings_form_group(
                    cx,
                    ui.text("连接信息", "Conexión"),
                    vec![
                        self.settings_form_cell(
                            crate::InputKey::Provider,
                            ui.text("存储类型 s3 / oss", "Tipo de almacenamiento (s3 u oss)"),
                            compact,
                        ),
                        self.settings_form_cell(crate::InputKey::Region, "Region", compact),
                        self.settings_form_cell(crate::InputKey::Endpoint, "Endpoint", compact),
                        self.settings_form_cell(crate::InputKey::Bucket, "Bucket", compact),
                    ],
                    compact,
                ))
                .child(settings_form_group(
                    cx,
                    ui.text("访问凭证", "Credenciales de acceso"),
                    vec![
                        self.settings_form_cell(crate::InputKey::AccessKey, "Access Key ID", compact),
                        self.settings_form_cell(
                            crate::InputKey::SecretKey,
                            "Secret Access Key",
                            compact,
                        ),
                        self.settings_form_cell(
                            crate::InputKey::SessionToken,
                            ui.text("Session Token（可选）", "Token de sesión (opcional)"),
                            compact,
                        ),
                    ],
                    compact,
                ))
                .child(div().text_xs().text_color(muted).child(ui.text(
                    "密钥留空则沿用已保存的密钥。",
                    "Si dejas las claves vacías, se conservan las guardadas.",
                )))
                .child(settings_form_group(
                    cx,
                    ui.text("方案与路径", "Perfil y ruta"),
                    vec![
                        self.settings_form_cell(
                            crate::InputKey::StorageProfileName,
                            ui.text(
                                "配置名称（重命名或另存为时使用）",
                                "Nombre para renombrar o guardar como nueva configuración",
                            ),
                            compact,
                        ),
                        self.settings_form_cell(
                            crate::InputKey::Prefix,
                            ui.text("资料库前缀", "Prefijo de la biblioteca"),
                            compact,
                        ),
                        self.settings_form_cell(
                            crate::InputKey::PathStyle,
                            ui.text("S3 路径模式 true / false", "S3 path-style (true o false)"),
                            compact,
                        ),
                    ],
                    compact,
                ))
                .child(
                    div()
                        .p_3()
                        .rounded_md()
                        .text_xs()
                        .text_color(if oss_active {
                            cx.theme().foreground
                        } else {
                            muted
                        })
                        .when(oss_active, |v| v.bg(cx.theme().accent))
                        .child(ui.text(
                            "阿里云 OSS：存储类型选 oss，Endpoint 填 https://oss-cn-hangzhou.aliyuncs.com，Region 填 cn-hangzhou（不是 auto 或 oss-cn-hangzhou），Bucket 单独填写。",
                            "Para Alibaba Cloud OSS, elige oss, escribe https://oss-cn-hangzhou.aliyuncs.com como endpoint y cn-hangzhou como región. Indica el bucket por separado.",
                        )),
                )
                .child(div().text_xs().text_color(muted).child(ui.text(
                    "「保存当前配置」更新正在使用的存储，密钥留空则沿用已保存的密钥；「另存为新配置」会再存一份并立即切换；「重命名当前配置」使用上方配置名称。",
                    "Al guardar, los campos de claves vacíos conservan sus valores. Puedes crear otra configuración o cambiar el nombre de la actual.",
                )))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            self.button(
                                "save-storage",
                                ui.text("保存当前配置", "Guardar configuración actual"),
                                Action::SaveStorage,
                                cx,
                            )
                            .primary()
                            .disabled(save_disabled),
                        )
                        .child(
                            self.button(
                                "save-storage-profile",
                                ui.text(
                                    "另存为新配置",
                                    "Guardar como nueva configuración",
                                ),
                                Action::SaveStorageProfile,
                                cx,
                            )
                            .outline()
                            .disabled(save_disabled),
                        )
                        .child(
                            self.button(
                                "rename-storage-profile",
                                ui.text(
                                    "重命名当前配置",
                                    "Cambiar nombre de la configuración",
                                ),
                                Action::RenameStorageProfile,
                                cx,
                            )
                            .outline()
                            .disabled(
                                save_disabled
                                    || self.data.active_storage_profile.is_empty(),
                            ),
                        )
                        .child(
                            self.button(
                                "test-storage",
                                ui.text("测试连接", "Probar conexión"),
                                Action::TestStorage,
                                cx,
                            )
                            .outline()
                            .disabled(busy),
                        ),
                );
            storage_card = storage_card.child(form);
        }
        let retention_open = self
            .settings
            .cloud_retention_open
            .unwrap_or(self.cloud.plan.is_some());
        let retention_summary = match ui {
            UiLang::Zh => format!(
                "留 {} 份 · 近 {} 天 · 孤立宽限 {} 天",
                self.cloud.retention.keep_last,
                self.cloud.retention.keep_days,
                self.cloud.retention.orphan_days
            ),
            UiLang::Es => format!(
                "Conservar {} · últimos {} días · huérfanos {} días",
                self.cloud.retention.keep_last,
                self.cloud.retention.keep_days,
                self.cloud.retention.orphan_days
            ),
        };
        let mut retention_card = panel(cx).gap_2().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .flex_wrap()
                .child(
                    self.button(
                        "settings-toggle-cloud-retention",
                        match (ui, retention_open) {
                            (UiLang::Zh, true) => "备份保留与清理策略 ▴",
                            (UiLang::Zh, false) => "备份保留与清理策略 ▾",
                            (UiLang::Es, true) => "Conservación y limpieza de copias ▴",
                            (UiLang::Es, false) => "Conservación y limpieza de copias ▾",
                        },
                        Action::SettingsToggle(SettingsDisclosure::CloudRetention),
                        cx,
                    )
                    .outline()
                    .small()
                    .aria_expanded(retention_open),
                )
                .child(div().text_xs().text_color(muted).child(retention_summary)),
        );
        if retention_open {
            retention_card = retention_card.child(self.cloud_retention_body(cx));
        }
        div()
            .flex()
            .flex_col()
            .gap_4()
            .w_full()
            .min_w_0()
            .child(local_card)
            .child(cloud_card)
            .child(storage_card)
            .child(retention_card)
            .into_any_element()
    }

    fn settings_system_tab(&self, cx: &mut Context<Self>, compact: bool) -> AnyElement {
        let ui = self.ui_lang;
        let muted = cx.theme().muted_foreground;
        let cloud_busy = self.tasks.cloud.is_running();
        let mut media = panel(cx)
            .child(settings_card_header(
                cx,
                ui.text(
                    "本机资料与音视频存储",
                    "Datos locales y almacenamiento multimedia",
                ),
                ui.text(
                    "查看资料目录，释放可恢复的本机媒体副本或清理未引用缓存。",
                    "Consulta la carpeta de datos, libera copias recuperables o limpia caché sin referencias.",
                ),
                None,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(ui.text("本机资料目录", "Carpeta de datos local")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(compact, |v| v.flex_wrap())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .font_family("ui-monospace")
                                    .truncate()
                                    .child(self.lib.root.to_string_lossy().to_string()),
                            )
                            .child(
                                self.button(
                                    "settings-copy-data-root",
                                    ui.text("复制路径", "Copiar ruta"),
                                    Action::CopySelection(
                                        self.lib.root.to_string_lossy().to_string(),
                                    ),
                                    cx,
                                )
                                .outline()
                                .small(),
                            ),
                    ),
            )
            .child(settings_divider(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(ui.text(
                                "本地音视频存储",
                                "Almacenamiento local de audio y vídeo",
                            )),
                    )
                    .child(div().text_xs().text_color(muted).child(ui.text(
                        "释放已验证可从备份恢复的本机媒体副本，或清理未引用的视频缓存。",
                        "Libera copias locales verificadas que puedes recuperar desde una copia de seguridad o limpia la caché de vídeo sin referencias.",
                    ))),
            );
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
            let retained = plan.retained.len();
            let mut preview = div()
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(cx.theme().border)
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(summary),
                );
            if retained > 0 {
                preview = preview.child(div().text_sm().child(match ui {
                    UiLang::Zh => format!("将保留 {retained} 个文件"),
                    UiLang::Es => format!("Se conservan {retained} archivos"),
                }));
            }
            if self.settings.media_release_details || (plan.files() == 0 && retained <= 5) {
                for item in plan.eligible() {
                    preview = preview.child(div().text_xs().child(format!(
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
                    preview = preview.child(div().text_xs().child(format!("{name} · {reason}")));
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
            actions = actions.child(
                self.button(
                    "release-back",
                    ui.text("返回", "Volver"),
                    Action::CancelMediaRelease,
                    cx,
                )
                .outline(),
            );
            media = media.child(preview.child(actions));
        } else {
            media = media.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        self.button(
                            "preview-media-release",
                            ui.text("检查可释放空间", "Comprobar espacio disponible"),
                            Action::PreviewMediaRelease,
                            cx,
                        )
                        .outline()
                        .disabled(cloud_busy),
                    )
                    .child(
                        self.button(
                            "preview-unreferenced-video-cache",
                            ui.text("清理未引用的缓存", "Limpiar caché sin referencias"),
                            Action::PreviewUnreferencedVideoCache,
                            cx,
                        )
                        .outline()
                        .disabled(cloud_busy || !domains::media_idle(self)),
                    ),
            );
        }
        if !self.settings.released_media.is_empty() {
            let mut released = div()
                .flex()
                .flex_col()
                .gap_2()
                .border_t_1()
                .border_color(cx.theme().border)
                .pt_3()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(cx.theme().muted_foreground)
                        .child(ui.text(
                            "可从备份恢复的本机副本",
                            "Copias locales recuperables desde la copia de seguridad",
                        )),
                );
            for (index, item) in self.settings.released_media.iter().enumerate() {
                released = released.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            div()
                                .text_xs()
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
                            .small()
                            .disabled(cloud_busy),
                        ),
                );
            }
            media = media.child(released);
        }
        let credential_locked = self.tasks.foreground.is_running()
            || self.tasks.video_job.is_some()
            || self.tasks.audio_subtitles.lane.is_running()
            || self.chat.running
            || self.chatgpt.busy();
        let credential_mode = settings_badge(
            cx,
            if self.settings.secure_credentials {
                ui.text("系统凭证库", "Almacén del sistema")
            } else {
                ui.text("本机 SQLite（默认）", "SQLite local (predeterminado)")
            },
            false,
        );
        let mut credential = panel(cx)
            .child(settings_card_header(
                cx,
                ui.text("密钥存储", "Almacén de claves"),
                ui.text(
                    "选择 API 密钥与登录加密密钥的保存位置",
                    "Elige dónde se guardan las claves de API y de cifrado de sesión",
                ),
                Some(credential_mode.into_any_element()),
            ))
            .child(
                Switch::new("credential-security-mode")
                    .label(ui.text(
                        "使用系统凭证库保护密钥",
                        "Proteger las claves con el almacén del sistema",
                    ))
                    .checked(self.settings.secure_credentials)
                    .disabled(credential_locked)
                    .on_click(cx.listener(|this, checked: &bool, window, cx| {
                        this.handle(Action::CredentialMode(*checked), window, cx)
                    })),
            )
            .when(credential_locked, |v| {
                v.child(div().text_xs().text_color(muted).child(ui.text(
                    "有进行中的 AI 或媒体任务时暂不可切换。",
                    "No se puede cambiar mientras haya tareas de IA o multimedia activas.",
                )))
            })
            .child(div().text_xs().text_color(muted).child(ui.text(
                "默认关闭：API 密钥及 ChatGPT 登录加密密钥保存到本机 SQLite，不访问钥匙串。主动开启后使用系统凭证库，系统可能要求授权。",
                "De forma predeterminada las claves de API y las claves de cifrado de ChatGPT se guardan en SQLite. Si cambias al almacén del sistema, puede que se solicite permiso.",
            )))
            .child(div().text_xs().text_color(muted).child(ui.text(
                "SQLite 中的密钥未额外加密。ChatGPT 登录凭证另行加密保存。应用导出的资料备份不包含这些凭证和密钥。",
                "Las claves de SQLite se guardan sin cifrado adicional. Las credenciales de ChatGPT se cifran por separado. Las copias excluyen las claves y credenciales.",
            )));
        if !self.settings.secure_credentials && self.data.needs_legacy_import {
            credential = credential.child(
                div()
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().danger.opacity(0.5))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_xs().child(ui.text(
                        "旧密钥还在钥匙串中。可重新输入后保存，或主动导入一次。",
                        "Hay claves antiguas en el llavero. Puedes volver a introducirlas o importarlas.",
                    )))
                    .child(
                        self.button(
                            "import-legacy-credentials",
                            ui.text(
                                "导入旧钥匙串密钥（可能需一次授权）",
                                "Importar claves antiguas del llavero",
                            ),
                            Action::ImportLegacyCredentials,
                            cx,
                        )
                        .outline()
                        .disabled(credential_locked),
                    ),
            );
        }
        let total = self.settings.runtime.components.len();
        let passed = self
            .settings
            .runtime
            .components
            .iter()
            .filter(|component| component.passed)
            .count();
        let missing = total - passed;
        let runtime_open = self.settings.runtime_details_open.unwrap_or(missing > 0);
        let runtime_summary = if missing == 0 {
            match ui {
                UiLang::Zh => format!("✓ 全部就绪 ({passed}/{total})"),
                UiLang::Es => format!("✓ Todo listo ({passed}/{total})"),
            }
        } else {
            match ui {
                UiLang::Zh => format!("缺少 {missing} 项"),
                UiLang::Es => format!("Faltan {missing} componentes"),
            }
        };
        let runtime_badge = settings_badge(cx, runtime_summary, missing > 0);
        let runtime_header = div()
            .flex()
            .items_center()
            .gap_2()
            .flex_wrap()
            .child(runtime_badge)
            .child(
                self.button(
                    "runtime-refresh",
                    ui.text("重新检查", "Volver a comprobar"),
                    Action::Refresh,
                    cx,
                )
                .outline()
                .small(),
            )
            .child(
                self.button(
                    "settings-toggle-runtime-details",
                    match (ui, runtime_open) {
                        (UiLang::Zh, true) => "收起详情 ▴",
                        (UiLang::Zh, false) => "详情 ▾",
                        (UiLang::Es, true) => "Ocultar detalles ▴",
                        (UiLang::Es, false) => "Detalles ▾",
                    },
                    Action::SettingsToggle(SettingsDisclosure::RuntimeDetails),
                    cx,
                )
                .outline()
                .small()
                .aria_expanded(runtime_open),
            );
        let mut runtime = panel(cx).child(settings_card_header(
            cx,
            ui.text("运行环境", "Entorno de ejecución"),
            if self.settings.runtime.packaged {
                ui.text(
                    "正在使用安装包内运行库",
                    "Usando las bibliotecas de la aplicación",
                )
            } else {
                ui.text(
                    "开发模式：使用本机运行库",
                    "Modo de desarrollo con bibliotecas locales",
                )
            },
            Some(runtime_header.into_any_element()),
        ));
        if runtime_open {
            let mut list = div()
                .flex()
                .flex_col()
                .gap_2()
                .border_t_1()
                .border_color(cx.theme().border)
                .pt_3();
            for component in &self.settings.runtime.components {
                list = list.child(
                    div()
                        .text_xs()
                        .whitespace_normal()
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
            runtime = runtime.child(list);
        }
        div()
            .flex()
            .flex_col()
            .gap_4()
            .w_full()
            .min_w_0()
            .child(media)
            .child(credential)
            .child(self.settings_telemetry_card(cx))
            .child(runtime)
            .into_any_element()
    }

    fn settings_telemetry_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let enabled = self.telemetry.enabled();
        let mut card = panel(cx)
            .child(settings_card_header(
                cx,
                ui.text("匿名界面统计", "Estadísticas anónimas de interfaz"),
                ui.text(
                    "仅采集界面布局与交互的结构化信息，默认关闭。绝不会发送文件、字幕、闪卡内容、提示词或密钥。",
                    "Solo se recopilan datos estructurados de diseño e interacción. Desactivado por defecto. Nunca se envían archivos, subtítulos, contenido de tarjetas, instrucciones de IA ni claves.",
                ),
                None,
            ))
            .child(
                Switch::new("telemetry-enabled")
                    .label(ui.text("启用匿名界面统计", "Activar estadísticas anónimas"))
                    .checked(enabled)
                    .disabled(self.telemetry.forced_off() || self.telemetry_ui.pending_change.is_some())
                    .on_click(cx.listener(|this, checked: &bool, window, cx| {
                        this.handle(Action::TelemetryEnabled(*checked), window, cx);
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        self.button(
                            "telemetry-preview",
                            ui.text("查看最近采集的原始 JSON", "Ver JSON reciente"),
                            Action::TelemetryPreview,
                            cx,
                        )
                        .outline()
                        .small()
                        .aria_expanded(self.telemetry_ui.preview_open),
                    )
                    .child(
                        self.button(
                            "telemetry-reset",
                            ui.text("重置匿名设备 ID", "Restablecer ID anónimo"),
                            Action::TelemetryReset,
                            cx,
                        )
                        .outline()
                        .small()
                        .disabled(!enabled || self.telemetry_ui.pending_change.is_some()),
                    ),
            );
        if self.telemetry.forced_off() {
            card = card.child(div().text_xs().child(ui.text(
                "CLARORA_NO_TELEMETRY / DO_NOT_TRACK 已强制关闭统计。",
                "CLARORA_NO_TELEMETRY / DO_NOT_TRACK desactiva las estadísticas.",
            )));
        } else if !self.telemetry.has_endpoint() {
            card = card.child(div().text_xs().child(ui.text(
                "未配置上报地址，启用后仅在本机记录预览。",
                "Sin dirección de envío. Al activar, solo se registra una vista previa local.",
            )));
        }
        if self.telemetry_ui.preview_open {
            let recent = self.telemetry.recent_json_preview(10);
            if recent.is_empty() {
                card = card.child(
                    div()
                        .text_xs()
                        .child(ui.text("暂无采集事件", "No hay eventos registrados")),
                );
            } else {
                card =
                    card.child(
                        div()
                            .id("telemetry-recent-json")
                            .w_full()
                            .min_w_0()
                            .overflow_x_scroll()
                            .child(div().flex().flex_col().gap_2().children(
                                recent.into_iter().map(|event| {
                                    div()
                                        .text_xs()
                                        .font_family("ui-monospace")
                                        .whitespace_nowrap()
                                        .child(event)
                                }),
                            )),
                    );
            }
        }
        card.into_any_element()
    }

    fn settings_form_cell(&self, key: crate::InputKey, label: &str, compact: bool) -> Div {
        div()
            .when(compact, |v| v.w_full())
            .when(!compact, |v| v.flex_1().min_w(px(220.)))
            .child(self.field(key, label))
    }
}

fn settings_tab_label(ui: UiLang, tab: SettingsTab) -> &'static str {
    match tab {
        SettingsTab::General => ui.text("通用与学习", "General y estudio"),
        SettingsTab::Ai => ui.text("AI 服务", "Servicio de IA"),
        SettingsTab::Dictionary => ui.text("词典", "Diccionario"),
        SettingsTab::Transcription => ui.text("语音转写", "Transcripción"),
        SettingsTab::Backup => ui.text("同步与备份", "Sincronización y copias"),
        SettingsTab::System => ui.text("本机与安全", "Equipo y seguridad"),
    }
}

fn settings_tab_subtitle(ui: UiLang, tab: SettingsTab) -> &'static str {
    match tab {
        SettingsTab::General => ui.text(
            "界面语言、翻译目标、外观主题、每日学习量与桌面悬浮窗。",
            "Idioma, traducción, tema, límite diario y ventana flotante.",
        ),
        SettingsTab::Ai => ui.text(
            "配置驱动学习助手、字幕翻译与学习路线的 ChatGPT 会员或自定义 API。",
            "Configura tu suscripción de ChatGPT o una API compatible para el asistente y las traducciones.",
        ),
        SettingsTab::Dictionary => ui.text(
            "导入本机 MDict 词典；在字幕或闪卡中划选单词后点击浮动操作条即可查词。",
            "Importa un diccionario MDict local y consulta palabras desde la barra flotante al seleccionar texto en subtítulos o tarjetas.",
        ),
        SettingsTab::Transcription => ui.text(
            "选择本地离线模型或远端 API 进行音视频字幕与跟读转写。",
            "Elige modelos locales sin conexión o una API remota para subtítulos y práctica oral.",
        ),
        SettingsTab::Backup => ui.text(
            "导出/导入本机 ZIP，或连接自有 S3/OSS 进行云同步与版本恢复。",
            "Exporta o importa un ZIP local, o usa tu propio S3/OSS para sincronizar y restaurar copias.",
        ),
        SettingsTab::System => ui.text(
            "查看本机资料目录、释放媒体空间、管理密钥安全与排查运行环境。",
            "Consulta la carpeta local, libera espacio multimedia, gestiona claves y revisa el entorno.",
        ),
    }
}

fn settings_card_header(cx: &App, title: &str, subtitle: &str, right: Option<AnyElement>) -> Div {
    let mut left = div().flex().flex_col().gap_1().flex_1().min_w_0().child(
        div()
            .text_lg()
            .font_weight(FontWeight::SEMIBOLD)
            .child(title.to_string()),
    );
    if !subtitle.is_empty() {
        left = left.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(subtitle.to_string()),
        );
    }
    let mut row = div()
        .flex()
        .items_start()
        .justify_between()
        .gap_3()
        .flex_wrap()
        .child(left);
    if let Some(right) = right {
        row = row.child(right);
    }
    row
}

fn settings_badge(cx: &App, text: impl Into<SharedString>, danger: bool) -> Div {
    let color = if danger {
        cx.theme().danger
    } else {
        cx.theme().primary
    };
    div()
        .px_2()
        .py_1()
        .rounded_full()
        .bg(color.opacity(0.14))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .min_w_0()
        .max_w_full()
        .whitespace_normal()
        .child(text.into())
}

fn settings_row(
    cx: &App,
    compact: bool,
    title: &str,
    description: &str,
    control: AnyElement,
) -> Div {
    let copy = div()
        .flex()
        .flex_col()
        .gap_1()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .child(title.to_string()),
        )
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(description.to_string()),
        );
    let row = div()
        .w_full()
        .border_t_1()
        .border_color(cx.theme().border)
        .pt_3()
        .child(copy)
        .child(control);
    if compact {
        row.flex().flex_col().items_start().gap_2()
    } else {
        row.flex().items_center().justify_between().gap_4()
    }
}

fn settings_divider(cx: &App) -> Div {
    div().w_full().h(px(1.)).bg(cx.theme().border)
}

fn settings_form_group(cx: &App, title: &str, cells: Vec<Div>, compact: bool) -> Div {
    let mut grid = div().flex().gap_3().flex_wrap().w_full();
    if compact {
        grid = grid.flex_col();
    }
    for cell in cells {
        grid = grid.child(cell);
    }
    div()
        .flex()
        .flex_col()
        .gap_2()
        .w_full()
        .min_w_0()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().muted_foreground)
                .child(title.to_string()),
        )
        .child(grid)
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
        Some((light, full)) => match ui {
            UiLang::Zh => format!(
                "上次估算（资料变化后请重新估算）：轻量 {} · {} 个来源仅保存链接；完整 {} · {} 个来源仅保存链接。",
                backup_size(light.bytes),
                light.link_only,
                backup_size(full.bytes),
                full.link_only
            ),
            UiLang::Es => format!(
                "Última estimación: ligera {}, {} enlaces. Completa {}, {} enlaces. Vuelve a calcularla si cambian los datos.",
                backup_size(light.bytes),
                light.link_only,
                backup_size(full.bytes),
                full.link_only
            ),
        },
        None => ui
            .text(
                "尚未估算：点击「估算备份大小」查看两种范围的原始附件量与仅链接来源数。",
                "Estima el tamaño para comparar el volumen de archivos y el número de enlaces en cada tipo de copia.",
            )
            .into(),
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
