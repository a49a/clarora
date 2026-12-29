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

    pub(super) fn audio_learning_mode(
        &self,
        available: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        use crate::app_state::AudioLayout;
        let view = cx.weak_entity();
        let ui = self.ui_lang;
        let blind = self.audio.blind.enabled;
        let layout = self.audio.layout;
        let modes = [
            (AudioLayout::Immersive, ui.text("沉浸精听", "Inmersiva")),
            (AudioLayout::Reading, ui.text("阅读模式", "Lectura")),
        ];
        let title = if blind {
            ui.text("按意群", "Grupos")
        } else {
            match layout {
                AudioLayout::Immersive => ui.text("沉浸精听", "Inmersiva"),
                AudioLayout::Reading => ui.text("阅读模式", "Lectura"),
            }
        };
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
        Button::new("audio-learning-mode")
            .small()
            .label(format!("{title} ▾"))
            .dropdown_menu(move |mut menu, _, _| {
                if !blind {
                    for (mode, label) in modes {
                        menu = menu.item(crate::audio_player_ui::card_menu_action_item(
                            view.clone(),
                            label,
                            Action::AudioLayout(mode),
                            layout == mode,
                        ));
                    }
                    menu = menu.separator();
                }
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
                    if sense_saved || sense_stale {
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
        let group = self
            .audio
            .practices
            .iter()
            .find(|row| text(row, "id") == self.audio.practice_id)
            .map(|row| text(row, "name"))
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| self.ui_lang.text("未选择练习组", "Sin grupo").into());
        let group_disabled = busy || self.audio.practice_id.is_empty() || total == 0;
        let [english, translation, bilingual] = self.subtitle_import_options(false);
        let ui = self.ui_lang;
        let translation_name = ui.translation_name(self.settings.target_lang);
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
            .tooltip(ui.text("字幕、显示与音频管理", "Subtítulos, vista y biblioteca"))
            .dropdown_menu(move |mut menu, window, cx| {
                if !blind {
                    let sub_view = view.clone();
                    menu = menu.label(ui.text("字幕与显示", "Subtítulos y vista"));
                    let (english, translation, bilingual) =
                        (english.clone(), translation.clone(), bilingual.clone());
                    menu = menu.submenu(
                        ui.text("字幕处理", "Subtítulos"),
                        window,
                        cx,
                        move |mut menu, _, _| {
                            let view = sub_view.clone();
                            for (label, action, disabled) in [
                                (
                                    if has_cues {
                                        ui.text("重新生成字幕", "Regenerar subtítulos")
                                    } else {
                                        ui.text("生成字幕", "Generar subtítulos")
                                    },
                                    Action::Transcribe,
                                    !available || busy,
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
                                if !has_cues
                                    && matches!(
                                        action,
                                        Action::Translate | Action::TranscribeStronger
                                    )
                                {
                                    continue;
                                }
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
                            menu = menu.separator();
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
                                menu = menu.item(
                                    PopupMenuItem::new(label).disabled(!available).on_click(
                                        move |_, window, cx| {
                                            let _ = view.update(cx, |this, cx| {
                                                this.handle(action.clone(), window, cx)
                                            });
                                        },
                                    ),
                                );
                            }
                            menu
                        },
                    );
                    if has_cues {
                        let current_view = view.clone();
                        let font_view = view.clone();
                        menu = menu.submenu(
                            match ui {
                                UiLang::Zh => format!("字幕显示 · {font}px"),
                                UiLang::Es => format!("Vista · {font}px"),
                            },
                            window,
                            cx,
                            move |mut menu, window, cx| {
                                let current_view = current_view.clone();
                                menu = menu
                                    .item(
                                        PopupMenuItem::new(ui.text(
                                            "单独显示当前句",
                                            "Mostrar la frase actual por separado",
                                        ))
                                        .checked(current)
                                        .on_click(
                                            move |_, window, cx| {
                                                let _ = current_view.update(cx, |this, cx| {
                                                    this.handle(Action::AudioCurrent, window, cx)
                                                });
                                            },
                                        ),
                                    )
                                    .separator();
                                use gpui_component::slider::{Slider, SliderEvent, SliderState};
                                const SIZES: [u8; 7] = [14, 16, 18, 20, 24, 28, 32];
                                let index = SIZES.iter().position(|n| *n == font).unwrap_or(2);
                                let state = cx.new(|_| {
                                    SliderState::new()
                                        .min(0.)
                                        .max(6.)
                                        .step(1.)
                                        .default_value(index as f32)
                                });
                                let target = font_view.clone();
                                cx.subscribe_in(
                                    &state,
                                    window,
                                    move |_, _, event: &SliderEvent, window, cx| {
                                        if let SliderEvent::Change(value) = event {
                                            let size =
                                                SIZES[(value.start().round() as usize).min(6)];
                                            let _ = target.update(cx, |app, cx| {
                                                if app.audio.font_size != size {
                                                    app.handle(Action::AudioFont(size), window, cx)
                                                }
                                            });
                                        }
                                    },
                                )
                                .detach();
                                let reset = font_view.clone();
                                menu = menu
                                    .label(ui.text("字幕字号", "Tamaño"))
                                    .item(PopupMenuItem::element(move |_, _| {
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child("A")
                                            .child(
                                                div().w(px(136.)).child(
                                                    Slider::new(&state)
                                                        .horizontal()
                                                        .accessibility_label(
                                                            ui.text("字幕字号", "Tamaño"),
                                                        ),
                                                ),
                                            )
                                            .child(div().text_lg().child("A"))
                                    }))
                                    .item(
                                        PopupMenuItem::new(
                                            ui.text("恢复默认显示", "Restablecer vista"),
                                        )
                                        .on_click(
                                            move |_, window, cx| {
                                                let _ = reset.update(cx, |app, cx| {
                                                    if app.audio.show_current {
                                                        app.handle(
                                                            Action::AudioCurrent,
                                                            window,
                                                            cx,
                                                        );
                                                    }
                                                    app.handle(Action::AudioFont(18), window, cx);
                                                });
                                            },
                                        ),
                                    );
                                menu.max_h(px(360.))
                            },
                        );
                    }
                    menu = menu.separator();
                }
                let batch_view = view.clone();
                let group = group.clone();
                menu = menu.label(ui.text("当前练习组", "Grupo actual"));
                menu = menu.submenu(
                    ui.text("批量处理字幕", "Subtítulos por grupo"),
                    window,
                    cx,
                    move |mut menu, _, _| {
                        let view = batch_view.clone();
                        menu = menu
                            .item(PopupMenuItem::new(format!("{group} · {total}")).disabled(true));
                        let english_label: SharedString = ui
                            .text(
                                "整组生成英文字幕",
                                "Generar subtítulos en inglés para el grupo",
                            )
                            .into();
                        let chinese_label: SharedString = match ui {
                            UiLang::Zh => format!("整组翻译{translation_name}字幕").into(),
                            UiLang::Es => {
                                format!("Traducir los subtítulos del grupo al {translation_name}")
                                    .into()
                            }
                        };
                        for (label, mode) in [
                            (english_label, clarora_gpui::audio_batch::Mode::English),
                            (chinese_label, clarora_gpui::audio_batch::Mode::Chinese),
                        ] {
                            let view = view.clone();
                            menu = menu.item(
                                PopupMenuItem::new(label).disabled(group_disabled).on_click(
                                    move |_, window, cx| {
                                        let _ = view.update(cx, |this, cx| {
                                            this.handle(
                                                Action::AudioGroupSubtitles(mode),
                                                window,
                                                cx,
                                            )
                                        });
                                    },
                                ),
                            );
                        }
                        menu
                    },
                );
                menu = menu.item(
                    crate::audio_player_ui::card_menu_action_item(
                        view.clone(),
                        ui.text("只看星标音频", "Solo audios destacados"),
                        Action::AudioStarredReview,
                        starred_only,
                    )
                    .disabled(total == 0 && !starred_only),
                );
                if !blind {
                    let scene_view = view.clone();
                    menu = menu.separator().label(ui.text("学习辅助", "Ayudas"));
                    menu = menu.min_w(px(200.)).item(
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
                    );
                }
                menu = menu.separator();
                let controls = [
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
                menu.max_h(px(460.)).scrollable(true)
            })
    }
}
