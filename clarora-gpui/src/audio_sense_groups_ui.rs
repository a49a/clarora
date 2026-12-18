//! Audio sense-group confirmation dialog, listening list and session controls.
use super::*;
use crate::audio_sense_groups_controller::PracticePhase;
use clarora_gpui::audio_sense_groups::{Alignment, Policy, Source};
use clarora_gpui::audio_sense_groups_ai as sense_ai;

impl AppView {
    fn sense_dialog_audio_allowed(caps: &sense_ai::Capabilities) -> bool {
        caps.configured && caps.provider.is_some() && caps.can_audio
    }

    fn sense_dialog_text_allowed(caps: &sense_ai::Capabilities, has_cues: bool) -> bool {
        caps.configured && caps.provider.is_some() && caps.can_text && has_cues
    }

    pub(super) fn open_audio_sense_groups_dialog(
        &mut self,
        preferred: Option<Source>,
        stale: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let ui = self.ui_lang;
        ensure!(self.page == "listening", "请先进入音频学习");
        ensure!(!self.audio.current_id.is_empty(), "请先选择音频");
        let audio_id = self.audio.current_id.clone();
        let name = self
            .audio
            .audios
            .iter()
            .find(|row| text(row, "id") == audio_id)
            .map(|row| text(row, "name"))
            .unwrap_or_default();
        let caps = sense_ai::capabilities(&self.lib);
        let has_cues =
            !clarora_gpui::audio_sense_groups::prepare_timed_cues(&self.audio.cues, u64::MAX / 2)
                .is_empty();
        let busy = self.tasks.audio_subtitles.working_audio(&audio_id);
        let interrupted = self.audio.sense.job.as_ref().is_some_and(|job| {
            job.state == clarora_gpui::audio_sense_groups::JobState::Interrupted
        });
        let duration_ms = self.sense_probe_duration_ms().unwrap_or(60_000).max(1);
        let audio_requests = sense_ai::estimate_requests(duration_ms, Source::NativeAudio);
        let text_requests = sense_ai::estimate_requests(duration_ms, Source::TimedCues);
        let audio_allowed = Self::sense_dialog_audio_allowed(&caps);
        let text_allowed = Self::sense_dialog_text_allowed(&caps, has_cues);
        let configured = caps.configured && caps.provider.is_some();
        let auth_issue = caps.auth_issue;
        let audio_unsupported = caps.audio_unsupported;
        let audio_unverified = configured && !audio_allowed && !audio_unsupported;
        let provider_label = caps.label.clone();
        let model = caps.model.clone();
        let default_source = match preferred {
            Some(Source::NativeAudio) if audio_allowed => Some(Source::NativeAudio),
            Some(Source::TimedCues) if text_allowed => Some(Source::TimedCues),
            _ if audio_allowed => Some(Source::NativeAudio),
            _ if text_allowed => Some(Source::TimedCues),
            _ => None,
        };
        let view = cx.entity().downgrade();
        let ui_lang = ui;
        window.open_dialog(cx, move |dialog, window, app| {
            let close_view = view.clone();
            let settings_view = view.clone();
            let generate_view = view.clone();
            let alternate_view = view.clone();
            let subtitle_view = view.clone();
            let mut content = div()
                .id("audio-sense-group-dialog")
                .flex()
                .flex_col()
                .gap_3()
                .w_full()
                .min_w_0()
                .text_sm();
            if stale {
                content = content.child(div().child(ui_lang.text(
                    "音频或原文字幕已变更，请重新生成。",
                    "El audio o los subtítulos originales han cambiado. Vuelve a generar los grupos.",
                )));
            } else if interrupted {
                content = content.child(div().child(ui_lang.text(
                    "上次生成已中断。",
                    "La generación anterior se interrumpió.",
                )));
            }
            content = content.child(
                div()
                    .text_xs()
                    .text_color(app.theme().muted_foreground)
                    .child(match ui_lang {
                        UiLang::Zh => format!("音频：{name}"),
                        UiLang::Es => format!("Audio: {name}"),
                    }),
            );
            let mut buttons = div().flex().flex_wrap().items_center().justify_end().gap_2();
            if !configured {
                let message = if auth_issue {
                    ui_lang.text(
                        "连接未授权，请检查凭证或模型权限。",
                        "La conexión no está autorizada. Revisa las credenciales o los permisos del modelo.",
                    )
                } else {
                    ui_lang.text(
                        "请先配置 AI 模型。",
                        "Configura primero un modelo de IA.",
                    )
                };
                content = content.child(div().child(message));
                buttons = buttons
                    .child(
                        Button::new("audio-sense-group-cancel")
                            .label(ui_lang.text("返回", "Volver"))
                            .outline()
                            .on_click(move |_, window, cx| {
                                let _ = &close_view;
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("audio-sense-group-open-settings")
                            .label(ui_lang.text("打开 AI 设置", "Abrir los ajustes de IA"))
                            .primary()
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                let _ = settings_view.update(cx, |this, cx| {
                                    this.handle(Action::Page("settings".into()), window, cx);
                                    cx.notify();
                                });
                            }),
                    );
            } else if default_source.is_none() {
                content = content
                    .child(div().child(ui_lang.text(
                        "需要带时间戳的原文字幕。",
                        "Se necesitan subtítulos originales sincronizados.",
                    )))
                    .child(
                        div()
                            .text_xs()
                            .text_color(app.theme().muted_foreground)
                            .child(ui_lang.text(
                                "可从“更多”导入原文字幕，或先生成原文字幕。",
                                "Importa subtítulos originales desde «Más» o genéralos primero.",
                            )),
                    );
                buttons = buttons
                    .child(
                        Button::new("audio-sense-group-cancel")
                            .label(ui_lang.text("返回", "Volver"))
                            .outline()
                            .on_click(move |_, window, cx| {
                                let _ = &close_view;
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("audio-sense-group-generate-subtitles")
                            .label(ui_lang.text("先生成原文字幕", "Generar los subtítulos originales"))
                            .primary()
                            .disabled(busy)
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                let _ = subtitle_view.update(cx, |this, cx| {
                                    this.handle(Action::Transcribe, window, cx);
                                    cx.notify();
                                });
                            }),
                    );
            } else {
                let source = default_source.unwrap();
                let requests = match source {
                    Source::NativeAudio => audio_requests,
                    Source::TimedCues => text_requests,
                };
                let confirmation = match (source, ui_lang) {
                    (Source::NativeAudio, UiLang::Zh) => format!(
                        "将音频片段发送给 {provider_label} 的 {model}。约 {requests} 次请求，重试可能增加费用。"
                    ),
                    (Source::NativeAudio, UiLang::Es) => format!(
                        "Se enviarán fragmentos de audio a {model} de {provider_label}. Unas {requests} solicitudes. Los reintentos pueden aumentar el coste."
                    ),
                    (Source::TimedCues, UiLang::Zh) => format!(
                        "将原文字幕与时间戳发送给 {provider_label} 的 {model}。约 {requests} 次请求，重试可能增加费用。"
                    ),
                    (Source::TimedCues, UiLang::Es) => format!(
                        "Se enviarán los subtítulos originales y sus marcas de tiempo a {model} de {provider_label}. Unas {requests} solicitudes. Los reintentos pueden aumentar el coste."
                    ),
                };
                content = content.child(div().child(confirmation));
                if audio_unsupported {
                    content = content.child(div().text_color(app.theme().muted_foreground).child(
                        ui_lang.text(
                            "此模型不支持音频输入。",
                            "Este modelo no admite la entrada de audio.",
                        ),
                    ));
                } else if audio_unverified {
                    content = content.child(div().text_color(app.theme().muted_foreground).child(
                        ui_lang.text(
                            "此配置暂未验证音频输入，可使用带时间戳字幕。",
                            "La entrada de audio aún no está verificada para esta configuración. Puedes usar subtítulos sincronizados.",
                        ),
                    ));
                }
                if !has_cues && text_allowed {
                    content = content.child(div().text_xs().text_color(app.theme().muted_foreground).child(
                        ui_lang.text(
                            "需要带时间戳的字幕分段时，请先生成或导入原文字幕。",
                            "Para segmentar con subtítulos sincronizados, genera o importa antes los subtítulos originales.",
                        ),
                    ));
                }
                if busy {
                    content = content.child(div().text_color(app.theme().muted_foreground).child(
                        ui_lang.text(
                            "正在处理此音频的字幕，完成后可生成意群。",
                            "Se están procesando los subtítulos de este audio. Después podrás generar los grupos.",
                        ),
                    ));
                }
                buttons = buttons
                    .child(
                        Button::new("audio-sense-group-cancel")
                            .label(ui_lang.text("返回", "Volver"))
                            .outline()
                            .on_click(move |_, window, cx| {
                                let _ = &close_view;
                                window.close_dialog(cx);
                            }),
                    );
                let alternate = match default_source {
                    Some(Source::NativeAudio) if text_allowed => Some(Source::TimedCues),
                    Some(Source::TimedCues) if audio_allowed => Some(Source::NativeAudio),
                    _ => None,
                };
                if let Some(alt) = alternate {
                    let label = match alt {
                        Source::NativeAudio => ui_lang
                            .text("将音频发送给模型", "Enviar el audio al modelo")
                            .to_string(),
                        Source::TimedCues => ui_lang
                            .text("用带时间戳的字幕分段", "Segmentar con subtítulos sincronizados")
                            .to_string(),
                    };
                    buttons = buttons.child(
                        Button::new("audio-sense-group-switch-mode")
                            .label(label)
                            .outline()
                            .disabled(busy)
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                let _ = alternate_view.update(cx, |this, cx| {
                                    if let Err(error) = this.open_audio_sense_groups_dialog(
                                        Some(alt),
                                        stale,
                                        window,
                                        cx,
                                    ) {
                                        this.report_status(
                                            FeedbackKind::Error,
                                            format!("切换分段方式失败：{error:#}"),
                                        );
                                    }
                                    cx.notify();
                                });
                            }),
                    );
                }
                buttons = buttons.child(
                    Button::new("audio-sense-group-generate")
                        .label(ui_lang.text("生成意群", "Generar grupos de sentido"))
                        .primary()
                        .disabled(busy)
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let _ = generate_view.update(cx, |this, cx| {
                                this.handle(
                                    Action::AudioSenseGroupsGenerate(source),
                                    window,
                                    cx,
                                );
                                cx.notify();
                            });
                        }),
                );
            }
            content = content.child(buttons);
            let viewport = window.viewport_size();
            dialog
                .title(match ui_lang {
                    UiLang::Zh => "按意群精听".to_string(),
                    UiLang::Es => "Escucha por grupos de sentido".to_string(),
                })
                .w((viewport.width - px(32.)).clamp(px(280.), px(540.)))
                .margin_top(((viewport.height - px(360.)) / 2.).max(px(16.)))
                .child(content)
        });
        Ok(())
    }

    pub(super) fn open_audio_sense_groups_delete_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let ui = self.ui_lang;
        ensure!(self.page == "listening", "请先进入音频学习");
        ensure!(!self.audio.current_id.is_empty(), "请先选择音频");
        let audio_id = self.audio.current_id.clone();
        let view = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, window, _| {
            let confirm = view.clone();
            let audio_id = audio_id.clone();
            dialog
                .title(ui.text("删除意群？", "¿Eliminar los grupos de sentido?"))
                .confirm()
                .w((window.viewport_size().width - px(32.)).clamp(px(280.), px(460.)))
                .margin_top(((window.viewport_size().height - px(260.)) / 2.).max(px(16.)))
                .button_props(
                    DialogButtonProps::default()
                        .cancel_text(ui.text("返回", "Volver"))
                        .ok_text(ui.text("删除意群", "Eliminar los grupos"))
                        .ok_variant(ButtonVariant::Danger),
                )
                .child(div().text_sm().child(ui.text(
                    "删除此音频的意群和分段进度？",
                    "¿Eliminar los grupos y el progreso por segmentos de este audio?",
                )))
                .on_ok(move |_, _window, cx| {
                    confirm
                        .update(cx, |this, cx| {
                            let result = this.delete_audio_sense_groups_now(&audio_id);
                            if let Err(error) = &result {
                                this.report_status(
                                    FeedbackKind::Error,
                                    format!("删除意群失败：{error:#}"),
                                );
                            }
                            cx.notify();
                            result.is_ok()
                        })
                        .unwrap_or(true)
                })
        });
        Ok(())
    }

    pub(super) fn regenerate_audio_sense_groups(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let preferred = self.sense_current_set().map(|set| set.source);
        let stale = self.audio.sense.saved.as_ref().is_some_and(|set| {
            self.audio
                .sense
                .stale_revision
                .as_deref()
                .is_some_and(|revision| revision == set.revision)
        }) || self
            .tasks
            .audio_sense_groups
            .notice
            .as_ref()
            .is_some_and(|notice| notice.state == TaskState::Failed);
        self.open_audio_sense_groups_dialog(preferred, stale, window, cx)
    }

    pub(super) fn audio_sense_group_list(&self, ui: UiLang, cx: &mut Context<Self>) -> AnyElement {
        let Some(practice) = self.audio.sense.practice.as_ref() else {
            return div().into_any_element();
        };
        let total = practice.segments().len();
        let current = practice.segment_index.min(total.saturating_sub(1));
        let source_label = match (practice.set.source, ui) {
            (Source::NativeAudio, UiLang::Zh) => "模型听写".to_string(),
            (Source::NativeAudio, UiLang::Es) => "Transcripción del modelo".to_string(),
            (Source::TimedCues, UiLang::Zh) => "来自原文字幕".to_string(),
            (Source::TimedCues, UiLang::Es) => "A partir de los subtítulos originales".to_string(),
        };
        let approximate = practice
            .segments()
            .iter()
            .any(|segment| segment.alignment == Alignment::Approximate);
        let skipped = !practice.set.payload.skipped.is_empty();
        let header = div()
            .id("audio-sense-group-header")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(match ui {
                        UiLang::Zh => format!("第 {} / {} 段", current + 1, total),
                        UiLang::Es => format!("Segmento {} de {}", current + 1, total),
                    }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("· {source_label}")),
            )
            .when(approximate, |row| {
                row.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(ui.text(
                            "· 部分时间边界为估计值。",
                            "· Algunos límites de tiempo son aproximados.",
                        )),
                )
            })
            .when(skipped, |row| {
                row.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            ui.text("· 已跳过长静音。", "· Se han omitido los silencios largos."),
                        ),
                )
            })
            .child(div().flex_1())
            .child(
                self.button(
                    "audio-sense-group-return",
                    ui.text("返回字幕", "Volver a los subtítulos"),
                    Action::AudioSenseGroupsExit,
                    cx,
                )
                .small()
                .outline(),
            );
        let scroll = self.audio.sense.scroll.clone();
        let list = uniform_list(
            "audio-sense-group-list",
            total,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let Some(practice) = this.audio.sense.practice.as_ref() else {
                    return Vec::new();
                };
                let current = practice.segment_index;
                let loading = practice.phase == PracticePhase::Loading;
                range
                    .filter_map(|index| {
                        let segment = practice.segments().get(index)?.clone();
                        let selected = index == current;
                        let start = clock(segment.start_ms as f64 / 1000.);
                        let end = clock(segment.end_ms as f64 / 1000.);
                        let alignment = segment.alignment;
                        Some(
                            div()
                                .id(("audio-sense-group-row", index))
                                .h(px(72.))
                                .w_full()
                                .px_4()
                                .py_2()
                                .flex()
                                .items_center()
                                .gap_3()
                                .cursor_pointer()
                                .border_l_2()
                                .border_color(if selected {
                                    cx.theme().primary
                                } else {
                                    cx.theme().background
                                })
                                .bg(if selected {
                                    cx.theme().accent
                                } else {
                                    cx.theme().background
                                })
                                .hover(|style| style.bg(cx.theme().muted))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.handle(Action::AudioSenseGroupsSelect(index), window, cx);
                                }))
                                .child(
                                    div()
                                        .w(px(92.))
                                        .flex_shrink_0()
                                        .text_xs()
                                        .font_family("ui-monospace")
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!("{start}–{end}")),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .when(!segment.text.is_empty(), |v| {
                                            v.child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(if selected { 16. } else { 15. }))
                                                    .when(selected, |d| {
                                                        d.font_weight(FontWeight::SEMIBOLD)
                                                    })
                                                    .child(segment.text.clone()),
                                            )
                                        })
                                        .when(segment.text.is_empty(), |v| {
                                            v.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(ui.text(
                                                        "仅有时间范围",
                                                        "Solo intervalo de tiempo",
                                                    )),
                                            )
                                        })
                                        .when(selected && loading, |v| {
                                            v.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(ui.text("正在定位…", "Cargando…")),
                                            )
                                        }),
                                )
                                .when(alignment == Alignment::Approximate, |row| {
                                    row.child(
                                        div()
                                            .flex_shrink_0()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("≈"),
                                    )
                                })
                                .when(selected, |row| {
                                    row.child(
                                        div()
                                            .flex_shrink_0()
                                            .text_xs()
                                            .text_color(cx.theme().primary)
                                            .child("▶"),
                                    )
                                })
                                .into_any_element(),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::FitList)
        .track_scroll(&scroll)
        .size_full();
        div()
            .id("audio-sense-group-practice")
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(list),
            )
            .into_any_element()
    }
    pub(super) fn sense_policy_label(&self, policy: Policy) -> String {
        match (self.ui_lang, policy) {
            (UiLang::Zh, Policy::Stop) => "段末暂停".into(),
            (UiLang::Es, Policy::Stop) => "Pausar al final".into(),
            (UiLang::Zh, Policy::Loop) => "循环本段".into(),
            (UiLang::Es, Policy::Loop) => "Repetir este segmento".into(),
            (UiLang::Zh, Policy::Advance) => "自动下一段".into(),
            (UiLang::Es, Policy::Advance) => "Pasar al siguiente".into(),
        }
    }

    pub(super) fn audio_sense_groups_footer(
        &self,
        ui: UiLang,
        available: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(practice) = self.sense_current_practice() else {
            return div();
        };
        let index = practice.segment_index;
        let total = practice.segments().len();
        let policy = practice.policy;
        let policy_label = format!("{} ▾", self.sense_policy_label(policy));
        let options = vec![
            (
                self.sense_policy_label(Policy::Stop),
                Action::AudioSenseGroupsPolicy(Policy::Stop),
                policy == Policy::Stop,
                false,
            ),
            (
                self.sense_policy_label(Policy::Loop),
                Action::AudioSenseGroupsPolicy(Policy::Loop),
                policy == Policy::Loop,
                false,
            ),
            (
                self.sense_policy_label(Policy::Advance),
                Action::AudioSenseGroupsPolicy(Policy::Advance),
                policy == Policy::Advance,
                false,
            ),
        ];
        let eof = self.media.snapshot.eof;
        let paused = self.media.snapshot.paused;
        let segment_label = match ui {
            UiLang::Zh => format!("第 {} / {} 段", index + 1, total),
            UiLang::Es => format!("Segmento {} de {}", index + 1, total),
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .px_4()
            .py_3()
            .border_t_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().muted)
            .flex_shrink_0()
            .when(available, |v| {
                v.child(self.waveform_view(cx))
                    .child(self.video_timeline(cx))
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_shrink_0()
                            .child(
                                self.transport_button(
                                    "audio-sense-group-prev",
                                    ui.text("上一段", "Segmento anterior"),
                                    Action::AudioSenseGroupsStep(-1),
                                    cx,
                                )
                                .disabled(!available || index == 0)
                                .tooltip(ui.text("上一段 · ←", "Segmento anterior · ←")),
                            )
                            .child(
                                self.player_icon(
                                    "audio-play",
                                    "play",
                                    if eof {
                                        ui.text(
                                            "重播本段 · 空格",
                                            "Volver a reproducir el segmento · Espacio",
                                        )
                                    } else if paused {
                                        ui.text("播放 · 空格", "Reproducir · Espacio")
                                    } else {
                                        ui.text("暂停 · 空格", "Pausar · Espacio")
                                    },
                                    Action::Play,
                                    cx,
                                )
                                .icon(Icon::new(IconName::ChevronDown).path(if paused {
                                    "ui/play.svg"
                                } else {
                                    "ui/pause.svg"
                                }))
                                .w(px(40.))
                                .h(px(40.))
                                .rounded_full()
                                .primary()
                                .disabled(!available),
                            )
                            .child(
                                self.transport_button(
                                    "audio-sense-group-next",
                                    ui.text("下一段", "Segmento siguiente"),
                                    Action::AudioSenseGroupsStep(1),
                                    cx,
                                )
                                .disabled(!available || index + 1 >= total)
                                .tooltip(ui.text("下一段 · →", "Segmento siguiente · →")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_family("ui-monospace")
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if available {
                                        format!(
                                            "{} / {}",
                                            clock(self.media.snapshot.position),
                                            clock(self.media.snapshot.duration)
                                        )
                                    } else {
                                        "00:00 / 00:00".into()
                                    }),
                            )
                            .child(self.study_speed_menu("audio-speed", cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(self.player_menu(
                                "audio-sense-group-policy",
                                policy_label,
                                options,
                                cx,
                            ))
                            .child(self.study_volume_control(
                                "audio-mute",
                                ui.text("静音 / 恢复音量", "Silenciar o activar sonido"),
                                false,
                                cx,
                            )),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(segment_label),
            )
    }
}
