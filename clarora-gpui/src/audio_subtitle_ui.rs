//! Frequent subtitle actions stay visible; occasional controls live in a short menu.
use super::*;

impl AppView {
    /// Source-only Skill label for one audio cue; hidden/blind cues stay unmarked.
    pub(super) fn audio_cue_skill_hint(&self, cue: &Cue, cx: &Context<Self>) -> Option<AnyElement> {
        if self.audio.blind.enabled {
            return None;
        }
        let (original, _) = subtitles::languages(std::slice::from_ref(cue));
        if original.trim().is_empty() {
            return None;
        }
        self.learning_skill_hint(&format!("audio-{}", cue.start.to_bits()), &original, cx)
    }

    pub(super) fn subtitle_import_options(&self, video: bool) -> [(String, Action); 3] {
        let ui = self.ui_lang;
        let lang = self.settings.target_lang;
        let name = ui.translation_name(lang);
        let (english, translation, bilingual) = if video {
            (
                "video-subtitle",
                "video-subtitle-translation",
                "video-subtitle-bilingual",
            )
        } else {
            ("subtitle-en", "subtitle-zh", "subtitle-bilingual")
        };
        [
            (
                ui.text("导入英文字幕", "Importar subtítulos en inglés")
                    .into(),
                Action::Pick(english.into()),
            ),
            (
                match ui {
                    UiLang::Zh => format!("导入仅{name}字幕"),
                    UiLang::Es => format!("Importar solo la traducción ({name})"),
                },
                Action::Pick(translation.into()),
            ),
            (
                match ui {
                    UiLang::Zh => format!("导入双语字幕（英文 + {name}）"),
                    UiLang::Es => format!("Importar subtítulos bilingües (inglés + {name})"),
                },
                Action::Pick(bilingual.into()),
            ),
        ]
    }

    pub(super) fn audio_group_subtitle_actions(
        &self,
        location: &str,
        total: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let disabled = self.tasks.audio_subtitles.lane.is_running()
            || self.audio.practice_id.is_empty()
            || total == 0;
        div()
            .id(SharedString::from(format!(
                "{location}-group-subtitle-actions"
            )))
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().accent.opacity(0.35))
            .px_3()
            .py_2()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(match ui { UiLang::Zh => format!("整个组 · {total} 条音频"), UiLang::Es => format!("Grupo completo · {total} audios") }),
            )
            .child(
                self.button(
                    format!("{location}-group-english"),
                    ui.text("整组生成英文字幕", "Generar subtítulos en inglés para el grupo"),
                    Action::AudioGroupSubtitles(clarora_gpui::audio_batch::Mode::English),
                    cx,
                )
                .outline()
                .h(px(32.))
                .disabled(disabled)
                .tooltip(ui.text("一键处理当前整个组，已有英文字幕跳过；不受搜索和筛选影响", "Procesa el grupo completo y omite los audios que ya tienen subtítulos en inglés.")),
            )
            .child(
                self.button(
                    format!("{location}-group-chinese"),
                    match ui { UiLang::Zh => format!("整组翻译{}字幕",
                        ui.translation_name(self.settings.target_lang)
                    ), UiLang::Es => format!("Traducir los subtítulos del grupo al {}",
                        ui.translation_name(self.settings.target_lang)
                    ) },
                    Action::AudioGroupSubtitles(clarora_gpui::audio_batch::Mode::Chinese),
                    cx,
                )
                .outline()
                .h(px(32.))
                .disabled(disabled)
                .tooltip(match ui { UiLang::Zh => format!("只补缺少{}的句子，已有{}保留；没有英文时先自动生成英文",
                    ui.translation_name(self.settings.target_lang),
                    ui.translation_name(self.settings.target_lang)
                ), UiLang::Es => format!("Completa las frases sin traducción al {} y conserva el {} existente. Genera el inglés si falta.",
                    ui.translation_name(self.settings.target_lang),
                    ui.translation_name(self.settings.target_lang)
                ) }),
            )
            .into_any_element()
    }

    pub(super) fn audio_subtitle_toolbar(
        &self,
        total: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let ui = self.ui_lang;
        let available = !self.audio.current_id.is_empty();
        let busy = self.tasks.audio_subtitles.lane.is_running();
        let has_cues = !self.audio.cues.is_empty();
        let target = self.settings.target_lang;
        let has_translation = subtitles::has_translation(&self.audio.cues, target);
        let generating = self.tasks.audio_subtitles.working(
            &self.audio.current_id,
            clarora_gpui::audio_batch::Mode::English,
        );
        let translating = self.tasks.audio_subtitles.working(
            &self.audio.current_id,
            clarora_gpui::audio_batch::Mode::Chinese,
        );
        div()
            .id("audio-subtitle-toolbar")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_4()
            .pb_3()
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(ui.text("当前音频", "Audio actual")),
            )
            .child(
                self.button(
                    "audio-generate-subtitles",
                    if generating {
                        ui.text("生成中…", "Generando…")
                    } else if has_cues {
                        ui.text("重新生成字幕", "Volver a generar subtítulos")
                    } else {
                        ui.text("生成字幕", "Generar subtítulos")
                    },
                    Action::Transcribe,
                    cx,
                )
                .primary()
                .h(px(32.))
                .disabled(!available)
                .tooltip(if !available {
                    ui.text("请先选择音频", "Selecciona un audio primero")
                } else if busy {
                    ui.text("已有任务正在处理，可切换音频试听；完成或在顶部取消后可再次生成", "Hay una tarea en curso. Puedes escuchar otro audio o cancelar la tarea desde la barra superior.")
                } else if has_cues {
                    ui.text("重新识别音频并替换现有字幕", "Transcribe de nuevo y sustituye los subtítulos")
                } else {
                    ui.text("识别当前音频，生成带时间轴的原文字幕", "Genera subtítulos del audio original con marcas de tiempo")
                }),
            )
            .child(
                self.button(
                    "audio-translate-subtitles",
                    if translating {
                        ui.text("翻译中…", "Traduciendo…").to_string()
                    } else if has_translation {
                        ui.text("重新翻译", "Volver a traducir").to_string()
                    } else {
                        match ui { UiLang::Zh => format!("翻译成{}",
                            ui.translation_name(self.settings.target_lang)
                        ), UiLang::Es => format!("Traducir al {}",
                            ui.translation_name(self.settings.target_lang)
                        ) }
                    },
                    Action::Translate,
                    cx,
                )
                .outline()
                .h(px(32.))
                .disabled(!available || !has_cues || busy)
                .tooltip(if !available {
                    ui.text("请先选择音频", "Selecciona un audio primero").to_string()
                } else if busy {
                    ui.text("已有任务正在处理，可切换音频试听；完成或在顶部取消后可再次生成", "Hay una tarea en curso. Puedes escuchar otro audio o cancelar la tarea desde la barra superior.").to_string()
                } else if !has_cues {
                    ui.text("请先生成字幕，或从“更多”导入原文字幕", "Genera subtítulos o importa los originales desde «Más»").to_string()
                } else if has_translation {
                    match ui { UiLang::Zh => format!("已有{}字幕；重新翻译会覆盖现有译文",
                        ui.translation_name(self.settings.target_lang)
                    ), UiLang::Es => format!("Ya hay subtítulos en {}. Si traduces de nuevo, se sustituirán.",
                        ui.translation_name(self.settings.target_lang)
                    ) }
                } else {
                    ui.text("翻译已有字幕，保留原文与时间轴", "Traduce los subtítulos y conserva el original y los tiempos").to_string()
                }),
            )
            .child(
                self.button(
                    "audio-transcribe-stronger",
                    ui.text("更高精度重转写", "Transcribir con mayor precisión"),
                    Action::TranscribeStronger,
                    cx,
                )
                .outline()
                .h(px(32.))
                .disabled(!available || busy || self.stronger_local_model().is_none())
                .tooltip(
                    self.stronger_local_model()
                        .map(|(model, _)| {
                            match ui { UiLang::Zh => format!("用 {} 重新识别当前音频，覆盖现有英文字幕和时间轴",
                                model.name
                            ), UiLang::Es => format!("Usa {} para volver a transcribir y sustituir los subtítulos y sus tiempos",
                                model.name
                            ) }
                        })
                        .unwrap_or_else(|| {
                            ui.text("仅当已下载更高精度的同语言本机模型时可用；可在设置 → 语音模型下载", "Descarga un modelo local más preciso para el mismo idioma en Ajustes → Modelos de voz.")
                                .into()
                        }),
                ),
            )
            .child(self.audio_subtitle_more(available, busy, total, cx))
            .child(self.audio_copy_full_button(cx))
            .child(
                div()
                    .flex_1()
                    .min_w(px(260.))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(if has_cues {
                        match ui { UiLang::Zh => format!("已载入 {} 句字幕 · 双击选词，拖选文字可复制或问 AI",
                            self.audio.cues.len()
                        ), UiLang::Es => format!("{} frases · Haz doble clic para elegir una palabra o selecciona texto para copiarlo o preguntar a la IA.",
                            self.audio.cues.len()
                        ) }
                    } else if available {
                        match ui { UiLang::Zh => format!("先生成字幕，再翻译成{}",
                            ui.translation_name(self.settings.target_lang)
                        ), UiLang::Es => format!("Genera subtítulos y tradúcelos al {}",
                            ui.translation_name(self.settings.target_lang)
                        ) }
                    } else {
                        ui.text("选择音频后生成字幕", "Selecciona un audio para generar subtítulos").into()
                    }),
            )
    }

    fn audio_copy_full_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let ui = self.ui_lang;
        let button = div().child(
            self.button(
                "audio-copy-all",
                ui.text("复制全文", "Copiar transcripción"),
                Action::AudioCopySubtitle(self.audio.current_id.clone(), None),
                cx,
            )
            .icon(Icon::default().path("ui/copy.svg"))
            .outline()
            .h(px(32.))
            .disabled(self.audio.current_id.is_empty() || self.audio.cues.is_empty())
            .tooltip(match ui { UiLang::Zh => format!("复制当前音频的全部字幕，包含已有{}，不含时间戳；拖选文字可单独复制或问 AI",
                ui.translation_name(self.settings.target_lang)
            ), UiLang::Es => format!("Copia los subtítulos, incluido el {}, sin marcas de tiempo. Selecciona texto para copiar un fragmento o preguntar a la IA.",
                ui.translation_name(self.settings.target_lang)
            ) }),
        );
        #[cfg(debug_assertions)]
        let button = {
            let state = self.subtitle_text.clone();
            button.on_children_prepainted(move |bounds, _, _| {
                state.borrow_mut().probe_audio_copy = bounds.first().copied();
            })
        };
        button
    }

    pub(super) fn audio_subtitle_more(
        &self,
        available: bool,
        busy: bool,
        total: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let view = cx.weak_entity();
        let current = self.audio.show_current;
        let has_scene_art = self.audio.scene_art.is_some();
        let scene_open = self.audio.scene_art_open && has_scene_art;
        let font = self.audio.font_size;
        let blind = self.audio.blind.enabled;
        let group_disabled = busy || self.audio.practice_id.is_empty() || total == 0;
        let [english, translation, bilingual] = self.subtitle_import_options(false);
        let ui = self.ui_lang;
        let translation_name = ui.translation_name(self.settings.target_lang);
        let sense_generating = self.tasks.audio_sense_groups.lane.is_running();
        let sense_saved = self.audio.sense.saved.is_some();
        let sense_incompatible = self.audio.sense.set_incompatible;
        let sense_interrupted = self.audio.sense.job.as_ref().is_some_and(|job| {
            job.state == clarora_gpui::audio_sense_groups::JobState::Interrupted
        });
        let sense_stale = self.audio.sense.saved.as_ref().is_some_and(|set| {
            self.audio
                .sense
                .stale_revision
                .as_deref()
                .is_some_and(|revision| revision == set.revision)
        });
        Button::new("audio-subtitle-options")
            .label(ui.text("更多", "Más"))
            .icon(IconName::Ellipsis)
            .small()
            .outline()
            .h(px(32.))
            .tooltip(if blind {
                ui.text("整组字幕操作", "Subtítulos del grupo")
            } else {
                ui.text(
                    "字幕、显示与分段精听",
                    "Subtítulos, vista y escucha por segmentos",
                )
            })
            .dropdown_menu(move |mut menu, window, cx| {
                if !blind {
                    for (label, action) in [
                        english.clone(),
                        translation.clone(),
                        bilingual.clone(),
                        (
                            ui.text("刷新字幕", "Actualizar subtítulos").into(),
                            Action::Refresh,
                        ),
                    ] {
                        let view = view.clone();
                        menu = menu.item(PopupMenuItem::new(label).disabled(!available).on_click(
                            move |_, window, cx| {
                                let _ = view
                                    .update(cx, |this, cx| this.handle(action.clone(), window, cx));
                            },
                        ));
                    }
                    let current_view = view.clone();
                    let scene_view = view.clone();
                    let font_view = view.clone();
                    menu = menu
                        .min_w(px(200.))
                        .separator()
                        .item(
                            PopupMenuItem::new(if has_scene_art {
                                ui.text("显示主题像素记忆图", "Mostrar ilustración pixel")
                            } else {
                                ui.text("生成主题像素记忆图 (AI)", "Generar ilustración pixel (IA)")
                            })
                            .checked(scene_open)
                            .disabled(!available)
                            .on_click(move |_, window, cx| {
                                let _ = scene_view.update(cx, |this, cx| {
                                    this.handle(Action::AudioSceneArtToggle, window, cx)
                                });
                            }),
                        )
                        .item(
                            PopupMenuItem::new(
                                ui.text("单独显示当前句", "Mostrar la frase actual por separado"),
                            )
                            .checked(current)
                            .on_click(move |_, window, cx| {
                                let _ = current_view.update(cx, |this, cx| {
                                    this.handle(Action::AudioCurrent, window, cx)
                                });
                            }),
                        )
                        .submenu(
                            match ui {
                                UiLang::Zh => format!("字幕字号 · {font}px"),
                                UiLang::Es => format!("Tamaño de subtítulos · {font} px"),
                            },
                            window,
                            cx,
                            move |mut menu, _, _| {
                                for size in [14, 16, 18, 20, 24, 28, 32] {
                                    let view = font_view.clone();
                                    menu = menu.item(
                                        PopupMenuItem::new(format!("{size}px"))
                                            .checked(font == size)
                                            .on_click(move |_, window, cx| {
                                                let _ = view.update(cx, |this, cx| {
                                                    this.handle(Action::AudioFont(size), window, cx)
                                                });
                                            }),
                                    );
                                }
                                menu.max_h(px(280.))
                            },
                        );
                    menu = menu.separator();
                }
                let english_label: SharedString = ui
                    .text(
                        "整组生成英文字幕",
                        "Generar subtítulos en inglés para el grupo",
                    )
                    .into();
                let chinese_label: SharedString = match ui {
                    UiLang::Zh => format!("整组翻译{translation_name}字幕").into(),
                    UiLang::Es => {
                        format!("Traducir los subtítulos del grupo al {translation_name}").into()
                    }
                };
                for (label, mode) in [
                    (english_label, clarora_gpui::audio_batch::Mode::English),
                    (chinese_label, clarora_gpui::audio_batch::Mode::Chinese),
                ] {
                    let view = view.clone();
                    menu = menu.item(PopupMenuItem::new(label).disabled(group_disabled).on_click(
                        move |_, window, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.handle(Action::AudioGroupSubtitles(mode), window, cx)
                            });
                        },
                    ));
                }
                menu = menu.separator();
                if sense_generating {
                    menu = menu.item(
                        PopupMenuItem::new(ui.text(
                            "已有意群生成任务。",
                            "Ya se están generando grupos de sentido.",
                        ))
                        .disabled(true),
                    );
                } else if sense_incompatible {
                    menu = menu.item(
                        PopupMenuItem::new(ui.text(
                            "当前版本无法读取这些意群。",
                            "Esta versión no puede leer estos grupos de sentido.",
                        ))
                        .disabled(true),
                    );
                } else {
                    let main_view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(ui.text("按意群精听", "Escucha por grupos de sentido"))
                            .disabled(!available)
                            .on_click(move |_, window, cx| {
                                let _ = main_view.update(cx, |this, cx| {
                                    this.handle(Action::AudioSenseGroupsOpen, window, cx)
                                });
                            }),
                    );
                    if sense_interrupted && !sense_saved {
                        menu = menu
                            .item(
                                PopupMenuItem::new(ui.text(
                                    "上次生成已中断。",
                                    "La generación anterior se interrumpió.",
                                ))
                                .disabled(true),
                            )
                            .item({
                                let view = view.clone();
                                PopupMenuItem::new(ui.text("重试", "Reintentar"))
                                    .disabled(!available)
                                    .on_click(move |_, window, cx| {
                                        let _ = view.update(cx, |this, cx| {
                                            this.handle(
                                                Action::AudioSenseGroupsRegenerate,
                                                window,
                                                cx,
                                            )
                                        });
                                    })
                            });
                    }
                    if sense_saved && !sense_stale {
                        menu = menu
                            .item({
                                let view = view.clone();
                                PopupMenuItem::new(
                                    ui.text("重新生成意群", "Volver a generar los grupos"),
                                )
                                .disabled(!available)
                                .on_click(move |_, window, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        this.handle(Action::AudioSenseGroupsRegenerate, window, cx)
                                    });
                                })
                            })
                            .item({
                                let view = view.clone();
                                PopupMenuItem::new(ui.text("删除意群", "Eliminar los grupos"))
                                    .disabled(!available)
                                    .on_click(move |_, window, cx| {
                                        let _ = view.update(cx, |this, cx| {
                                            this.handle(Action::AudioSenseGroupsDelete, window, cx)
                                        });
                                    })
                            });
                    } else if sense_stale {
                        menu = menu
                            .item({
                                let view = view.clone();
                                PopupMenuItem::new(
                                    ui.text("重新生成意群", "Volver a generar los grupos"),
                                )
                                .disabled(!available)
                                .on_click(move |_, window, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        this.handle(Action::AudioSenseGroupsRegenerate, window, cx)
                                    });
                                })
                            })
                            .item({
                                let view = view.clone();
                                PopupMenuItem::new(ui.text("删除意群", "Eliminar los grupos"))
                                    .disabled(!available)
                                    .on_click(move |_, window, cx| {
                                        let _ = view.update(cx, |this, cx| {
                                            this.handle(Action::AudioSenseGroupsDelete, window, cx)
                                        });
                                    })
                            });
                    }
                }
                menu
            })
    }
}
