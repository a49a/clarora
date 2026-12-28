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

    pub(super) fn audio_copy_full_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let label = self.ui_lang.text("复制全文字幕", "Copiar transcripción");
        let copied = self.audio.copied_at.as_ref().is_some_and(|(id, at)| {
            *id == self.audio.current_id && at.elapsed().as_millis() < 1600
        });
        let button = div().child(
            self.button(
                "audio-copy-all",
                "",
                Action::AudioCopySubtitle(self.audio.current_id.clone(), None),
                cx,
            )
            .when(!copied, |v| v.icon(Icon::default().path("ui/copy.svg")))
            .when(copied, |v| v.label("✓").text_color(cx.theme().primary))
            .w(px(32.))
            .ghost()
            .accessibility_label(label)
            .tooltip(label),
        );
        #[cfg(feature = "probes")]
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
        let reading = self.audio.reading_layout;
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
        let discovery_open = self.audio.discover.open;
        let starred_only = self.audio.starred_review;
        let can_transcribe_stronger = self.stronger_local_model().is_some();
        let has_cues = !self.audio.cues.is_empty();
        Button::new("audio-subtitle-options")
            .accessibility_label(ui.text("更多", "Más"))
            .label("•••")
            .small()
            .ghost()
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
                let controls = [
                    (
                        ui.text("沉浸精听", "Escucha inmersiva"),
                        Action::AudioReading(false),
                        !reading,
                        false,
                    ),
                    (
                        ui.text("阅读模式", "Modo lectura"),
                        Action::AudioReading(true),
                        reading,
                        false,
                    ),
                    (
                        ui.text("发现播客", "Explorar pódcasts"),
                        Action::AudioDiscoverToggle,
                        discovery_open,
                        false,
                    ),
                    (
                        ui.text("管理音频", "Gestionar audio"),
                        Action::Page("library".into()),
                        false,
                        false,
                    ),
                    (
                        ui.text("只看星标音频", "Solo audios destacados"),
                        Action::AudioStarredReview,
                        starred_only,
                        total == 0 && !starred_only,
                    ),
                ];
                for (label, action, checked, disabled) in controls {
                    menu = menu.item(
                        crate::audio_player_ui::card_menu_action_item(
                            view.clone(),
                            label,
                            action,
                            checked,
                        )
                        .disabled(disabled),
                    );
                }
                if !blind {
                    for (label, action, disabled) in [
                        (
                            if has_cues {
                                ui.text("重新生成字幕", "Regenerar subtítulos")
                            } else {
                                ui.text("生成字幕", "Generar subtítulos")
                            },
                            Action::Transcribe,
                            !available,
                        ),
                        (
                            ui.text("翻译字幕", "Traducir subtítulos"),
                            Action::Translate,
                            !has_cues || busy,
                        ),
                        (
                            ui.text("更高精度重转写", "Transcribir con mayor precisión"),
                            Action::TranscribeStronger,
                            !available || busy || !can_transcribe_stronger,
                        ),
                    ] {
                        menu = menu.item(
                            crate::audio_player_ui::card_menu_action_item(
                                view.clone(),
                                label,
                                action,
                                false,
                            )
                            .disabled(disabled),
                        );
                    }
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
