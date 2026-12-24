//! Audio workspace renders the current playback and library snapshots.
use super::*;
use clarora_gpui::media::SEEK_STEP;

fn card_menu_action_item(
    view: WeakEntity<AppView>,
    label: impl Into<SharedString>,
    action: Action,
    checked: bool,
) -> PopupMenuItem {
    PopupMenuItem::new(label)
        .checked(checked)
        .on_click(move |_, window, cx| {
            let view = view.clone();
            let action = action.clone();
            let handle = window.window_handle();
            cx.defer(move |cx| {
                let _ = handle.update(cx, move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| this.handle(action, window, cx));
                });
            });
        })
}

pub(super) fn paint_waveform_peaks(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    peaks: &[f32],
    color: Hsla,
) {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    let step = width / peaks.len().max(1) as f32;
    for (i, peak) in peaks.iter().enumerate() {
        let h = (peak * height * 0.8).max(1.);
        window.paint_quad(fill(
            Bounds::new(
                point(
                    bounds.left() + px(i as f32 * step),
                    bounds.top() + px((height - h) / 2.),
                ),
                size(px(step.max(1.) * 0.7), px(h)),
            ),
            color,
        ));
    }
}

impl AppView {
    pub(super) fn waveform_view(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let Some(waveform) = &self.audio.waveform else {
            return div()
                .text_sm()
                .child(if self.audio.waveform_rx.is_some() {
                    ui.text("正在读取真实音频波形…", "Cargando forma de onda…")
                } else {
                    ui.text(
                        "选择音频后显示波形",
                        "Selecciona un audio para ver la forma de onda",
                    )
                })
                .into_any_element();
        };
        let peaks = waveform.peaks.clone();
        let duration = waveform.duration;
        let position = self.media.snapshot.position;
        let range = self
            .media
            .session
            .audio_sentence()
            .map(|s| s.range)
            .or_else(|| self.media.session.loop_a.zip(self.media.session.loop_b));
        let a = range.map(|(a, _)| a);
        let b = range.map(|(_, b)| b);
        let bounds_cell = self.audio.waveform_bounds.clone();
        let color = cx.theme().primary;
        div()
            .w_full()
            .child(
                div()
                    .id("audio-waveform")
                    .relative()
                    .w_full()
                    .h(px(48.))
                    .cursor_pointer()
                    .child(
                        canvas(
                            move |bounds, _, _| bounds_cell.set(bounds),
                            move |bounds, _, window, _| {
                                let width = f32::from(bounds.size.width);
                                if let (Some(a), Some(b)) = (a, b) {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(
                                                bounds.left() + px((a / duration) as f32 * width),
                                                bounds.top(),
                                            ),
                                            size(
                                                px(((b - a) / duration) as f32 * width),
                                                bounds.size.height,
                                            ),
                                        ),
                                        rgba(0x36a58022),
                                    ));
                                }
                                paint_waveform_peaks(window, bounds, &peaks, color);
                                for (time, color) in [
                                    (Some(position), rgb(0xe87240)),
                                    (a, clip_selection_ui::edge_color(true)),
                                    (b, clip_selection_ui::edge_color(false)),
                                ] {
                                    if let Some(time) = time {
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                point(
                                                    bounds.left()
                                                        + px((time / duration).clamp(0., 1.)
                                                            as f32
                                                            * width),
                                                    bounds.top(),
                                                ),
                                                size(px(2.), bounds.size.height),
                                            ),
                                            color,
                                        ));
                                    }
                                }
                            },
                        )
                        .size_full(),
                    )
                    .when_some(self.media.session.loop_a, |v, time| {
                        v.child(clip_selection_ui::waveform_edge(time, duration, true))
                    })
                    .when_some(self.media.session.loop_b, |v, time| {
                        v.child(clip_selection_ui::waveform_edge(time, duration, false))
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            let bounds = this.audio.waveform_bounds.get();
                            if bounds.size.width <= px(0.) {
                                return;
                            }
                            let duration = this
                                .audio
                                .waveform
                                .as_ref()
                                .map(|w| w.duration)
                                .unwrap_or(0.);
                            let time = ((event.position.x - bounds.left()) / bounds.size.width)
                                .clamp(0., 1.) as f64
                                * duration;
                            let threshold = duration * 8. / f64::from(f32::from(bounds.size.width));
                            this.audio.waveform_drag = if !this.audio.clip_mode {
                                None
                            } else if event.modifiers.shift {
                                Some(true)
                            } else if event.modifiers.alt {
                                Some(false)
                            } else if this
                                .media
                                .session
                                .loop_a
                                .is_some_and(|a| (a - time).abs() < threshold)
                            {
                                Some(true)
                            } else if this
                                .media
                                .session
                                .loop_b
                                .is_some_and(|b| (b - time).abs() < threshold)
                            {
                                Some(false)
                            } else {
                                None
                            };
                            this.handle(
                                if let Some(start) = this.audio.waveform_drag {
                                    Action::Boundary(time, start)
                                } else {
                                    Action::SeekTo(time)
                                },
                                window,
                                cx,
                            );
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                        if !event.dragging() {
                            return;
                        }
                        let bounds = this.audio.waveform_bounds.get();
                        if bounds.size.width <= px(0.) {
                            return;
                        }
                        let duration = this
                            .audio
                            .waveform
                            .as_ref()
                            .map(|w| w.duration)
                            .unwrap_or(0.);
                        let time = ((event.position.x - bounds.left()) / bounds.size.width)
                            .clamp(0., 1.) as f64
                            * duration;
                        this.handle(
                            if let Some(start) = this.audio.waveform_drag {
                                Action::Boundary(time, start)
                            } else {
                                Action::SeekTo(time)
                            },
                            window,
                            cx,
                        );
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.audio.waveform_drag = None),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.audio.waveform_drag = None),
                    ),
            )
            .into_any_element()
    }
    pub(super) fn blind_panel(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let ready = !self.audio.current_id.is_empty()
            && self.audio.blind_pending.is_none()
            && self
                .audio
                .blind_settle_until
                .is_none_or(|t| Instant::now() >= t)
            && self
                .media
                .session
                .path
                .as_ref()
                .is_some_and(|p| p.to_string_lossy() == self.media.snapshot.path);
        let target = blind_listening::resolve(
            &self.audio.cues,
            self.media.snapshot.position,
            self.media.snapshot.duration,
        );
        let loop_range = self
            .media
            .session
            .loop_a
            .zip(self.media.session.loop_b)
            .filter(|(a, b)| self.media.session.mode == PlaybackMode::Ab && b > a);
        let can_sentence = |direction| {
            ready
                && blind_listening::sentence_target(
                    &self.audio.cues,
                    self.media.snapshot.position,
                    self.media.snapshot.duration,
                    self.audio.blind.revealed.as_ref(),
                    direction,
                    loop_range,
                )
                .is_some()
        };
        div()
            .id("blind-listening-controls")
            .flex()
            .flex_col()
            .gap_2()
            .px_5()
            .py_3()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        self.player_menu(
                            "blind-caption-display",
                            if self.audio.blind_chinese {
                                ui.text("查看：仅中文 ▾", "Mostrar solo la traducción ▾")
                            } else {
                                ui.text("查看：中英字幕 ▾", "Mostrar todos los subtítulos ▾")
                            }
                            .into(),
                            vec![
                                (
                                    ui.text("中英字幕", "Todos los subtítulos").into(),
                                    Action::AudioBlindChinese(false),
                                    !self.audio.blind_chinese,
                                    false,
                                ),
                                (
                                    ui.text("仅中文", "Solo traducción").into(),
                                    Action::AudioBlindChinese(true),
                                    self.audio.blind_chinese,
                                    false,
                                ),
                            ],
                            cx,
                        ),
                    )
                    .child(
                        self.button(
                            "blind-back-five",
                            match ui { UiLang::Zh => format!("回退 {SEEK_STEP} 秒"), UiLang::Es => format!("Retroceder {SEEK_STEP} s") },
                            Action::Seek(-SEEK_STEP),
                            cx,
                        )
                        .disabled(!ready),
                    )
                    .child(
                        self.button(
                            "blind-previous-sentence",
                            ui.text("上一句 ↑", "Frase anterior ↑"),
                            Action::AudioBlindSentence(-1),
                            cx,
                        )
                        .disabled(!can_sentence(-1)),
                    )
                    .child(
                        self.button(
                            "blind-repeat-sentence",
                            ui.text("从句首重听 R", "Repetir desde el inicio de la frase R"),
                            Action::AudioBlindSentence(0),
                            cx,
                        )
                        .disabled(!can_sentence(0)),
                    )
                    .child(
                        self.button(
                            "blind-next-sentence",
                            ui.text("下一句 ↓", "Frase siguiente ↓"),
                            Action::AudioBlindSentence(1),
                            cx,
                        )
                        .disabled(!can_sentence(1)),
                    )
                    .child(
                        self.button(
                            "blind-reveal",
                            if self.audio.blind_pending.is_some() {
                                ui.text("正在暂停…", "Pausando…")
                            } else if self.audio.blind.revealed.is_some() {
                                ui.text("收起文字 H", "Ocultar texto H")
                            } else if self.audio.blind_chinese {
                                ui.text("看中文 H", "Ver traducción H")
                            } else {
                                ui.text("看刚才一句 H", "Ver última frase H")
                            },
                            if self.audio.blind.revealed.is_some() {
                                Action::AudioBlindHide
                            } else {
                                Action::AudioBlindReveal
                            },
                            cx,
                        )
                        .primary()
                        .disabled(
                            !ready || (self.audio.blind.revealed.is_none() && target.is_none()),
                        ),
                    )
                    .when(self.audio.blind.revealed.is_some(), |v| {
                        v.child(
                            self.button(
                                "blind-resume",
                                ui.text("继续盲听 C", "Seguir escuchando C"),
                                Action::AudioBlindResume(false),
                                cx,
                            )
                            .disabled(!ready),
                        )
                    })
                    .when(self.media.snapshot.eof, |v| {
                        v.child(
                            self.button(
                                "blind-restart",
                                ui.text("从头再听", "Escuchar desde el inicio"),
                                Action::AudioBlindResume(true),
                                cx,
                            )
                            .disabled(!ready),
                        )
                    })
                    .child(
                        self.button("blind-full", ui.text("查看全文", "Ver transcripción"), Action::AudioBlind(false), cx)
                            .ghost(),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(if self.audio.cues.is_empty() {
                        ui.text("暂无字幕，仍可盲听；切回字幕模式可导入字幕。", "Puedes seguir escuchando. Vuelve al modo con subtítulos para importarlos.")
                    } else if self.audio.blind_chinese {
                        ui.text("查看时仅显示刚才一句的中文，英文保持遮挡；继续播放后重新遮住中文。", "Muestra solo la traducción de la última frase. Al seguir escuchando se oculta.")
                    } else if self.audio.blind.revealed.as_ref().is_some_and(|r| r.sparse) {
                        ui.text("已显示上一条字幕；继续播放会自动遮住文字。", "Se muestra el subtítulo anterior. Se ocultará al reanudar.")
                    } else {
                        ui.text("点击词块从对应单词播放，点击时间戳从句首播放；词时间为估算。", "Haz clic en una palabra para reproducir desde su posición aproximada o en el tiempo para ir al inicio de la frase.")
                    }),
            )
            .into_any_element()
    }
    fn audio_empty_state(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        panel(cx)
            .flex_1()
            .justify_center()
            .child(div().text_lg().child(ui.text("这个练习组还没有可学习的音频", "Este grupo todavía no tiene audios")))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text("可以切换到其他练习组，或导入一段音频。字幕可以稍后生成或导入。", "Cambia de grupo o importa un audio. Puedes añadir subtítulos después.")),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        self.button(
                            "empty-import-audio",
                            ui.text("导入音频", "Importar audio"),
                            Action::Pick("audio".into()),
                            cx,
                        )
                        .primary(),
                    )
                    .child(
                        self.button(
                            "empty-import-audio-directory",
                            ui.text("导入文件夹", "Importar carpeta"),
                            Action::Pick("audio-directory".into()),
                            cx,
                        )
                        .outline()
                        .tooltip(ui.text("选择文件夹后可导入当前组或新建练习组，文件名作为音频名", "Importa la carpeta en este grupo o en uno nuevo. Los archivos conservan su nombre.")),
                    )
                    .child(
                        self.button(
                            "empty-manage-audio",
                            ui.text("管理音频", "Gestionar audio"),
                            Action::Page("library".into()),
                            cx,
                        )
                        .outline(),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn audio_group_header_menu(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let group = self
            .audio
            .practices
            .iter()
            .find(|row| text(row, "id") == self.audio.practice_id)
            .map(|row| text(row, "name"))
            .unwrap_or_else(|| ui.text("选择练习组", "Elegir grupo").into());
        let options = self
            .audio
            .practices
            .iter()
            .map(|row| {
                let key = text(row, "id");
                (
                    text(row, "name"),
                    Action::AudioPractice(key.clone()),
                    key == self.audio.practice_id,
                    false,
                )
            })
            .collect();
        let label = if self.audio.practice_id.is_empty() {
            ui.text("选择练习组 ▾", "Elegir grupo ▾").to_string()
        } else {
            match ui {
                UiLang::Zh => format!("练习组：{} ▾", group.chars().take(24).collect::<String>()),
                UiLang::Es => format!("Grupo: {} ▾", group.chars().take(24).collect::<String>()),
            }
        };
        self.group_menu(
            "audio-header-group",
            label,
            options,
            ui.text("切换当前音频练习组", "Cambiar el grupo de audio"),
            cx,
        )
        .into_any_element()
    }

    pub(super) fn audio_current_header_menu(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let audios = self.learning_audios();
        let index = audios
            .iter()
            .position(|r| text(r, "id") == self.audio.current_id);
        let title = index
            .map(|i| text(audios[i], "name"))
            .unwrap_or_else(|| ui.text("选择音频", "Elegir audio").into());
        let options = audios
            .iter()
            .enumerate()
            .map(|(i, r)| {
                (
                    format!("{}  {}", i + 1, text(r, "name")),
                    Action::Audio(text(r, "id")),
                    Some(i) == index,
                    false,
                )
            })
            .collect();
        let label = if index.is_none() {
            ui.text("选择音频 ▾", "Elegir audio ▾").to_string()
        } else {
            match ui {
                UiLang::Zh => format!("当前音频：{} ▾", title.chars().take(20).collect::<String>()),
                UiLang::Es => format!(
                    "Audio actual: {} ▾",
                    title.chars().take(20).collect::<String>()
                ),
            }
        };
        self.group_menu(
            "audio-header-current",
            label,
            options,
            ui.text("切换当前音频", "Cambiar audio"),
            cx,
        )
        .into_any_element()
    }

    pub(super) fn audio_note_panel(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let width = (f32::from(window.viewport_size().width) - 16.)
            .clamp(280., clarora_gpui::assistant::DEFAULT_COLUMN);
        let audio = self
            .audio
            .audios
            .iter()
            .find(|row| text(row, "id") == self.audio.current_id)
            .map(|row| text(row, "name"))
            .unwrap_or_default();
        let header = div()
            .flex_shrink_0()
            .px_5()
            .py_4()
            .border_b_1()
            .border_color(cx.theme().border)
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(ui.text("音频笔记", "Notas del audio")),
                    )
                    .when(!audio.is_empty(), |v| {
                        v.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(audio),
                        )
                    }),
            )
            .child(div().flex_1())
            .child(
                self.button(
                    "audio-annotations-markdown",
                    ui.text("复制 Markdown", "Copiar Markdown"),
                    Action::AudioAnnotationsCopyMarkdown,
                    cx,
                )
                .ghost()
                .icon(Icon::default().path("ui/copy.svg"))
                .tooltip(ui.text(
                    "复制整篇总结与时间轴批注为 Markdown",
                    "Copia el resumen y las notas de la línea de tiempo en Markdown",
                )),
            )
            .child(
                self.button(
                    "audio-note-close",
                    ui.text("收起", "Ocultar"),
                    Action::AudioNote,
                    cx,
                )
                .outline(),
            );
        div()
            .id("audio-note")
            .absolute()
            .top_0()
            .right_0()
            .h_full()
            .w(px(width))
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .border_l_1()
            .border_color(cx.theme().border)
            .shadow_lg()
            .overflow_hidden()
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .child(header)
            .child(
                div()
                    .id("audio-note-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_5()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().muted_foreground)
                                    .child(ui.text("整篇总结", "Resumen completo")),
                            )
                            .child(Textarea::new(
                                self.inputs.textarea(crate::InputKey::AudioNote),
                            )),
                    )
                    .child(self.audio_annotations_section(cx)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px_5()
                    .py_4()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text(
                                "保存后写入当前音频，并随备份同步。",
                                "Las notas se guardan con el audio y se incluyen en las copias.",
                            )),
                    )
                    .child(
                        self.button(
                            "audio-save-note",
                            ui.text("保存音频笔记", "Guardar notas"),
                            Action::AudioNoteSave,
                            cx,
                        )
                        .primary()
                        .disabled(self.tasks.foreground.is_running()),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn audio_study(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.sync_audio_scene_art();
        self.sync_audio_annotations();
        let ui = self.ui_lang;
        let audios = self.learning_audios();
        let available = !self.audio.current_id.is_empty();
        let header = self.audio_study_header(ui, &audios, available, cx);
        let active = video_subtitles::active(&self.audio.cues, self.media.snapshot.position);
        let practice = self.sense_active();
        let transcript = if !practice && !self.audio.cues.is_empty() {
            Some(self.audio_study_transcript(ui, cx))
        } else {
            None
        };
        let reading = {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .overflow_hidden()
                .when(!practice, |v| {
                    v.when_some(self.audio.review.as_ref(), |v, review| {
                        v.child(self.audio_review_bar(review, cx))
                    })
                    .when(
                        !self.audio.blind.enabled
                            && self.audio.show_current
                            && !self.audio.cues.is_empty(),
                        |v| v.child(self.audio_current_cue(active, window, cx)),
                    )
                })
                .when(practice, |v| v.child(self.audio_sense_group_list(ui, cx)))
                .when(audios.is_empty(), |v| v.child(self.audio_empty_state(cx)))
                .when(!practice && !audios.is_empty() && self.audio.cues.is_empty(), |v| {
                    v.child(
                        div()
                            .flex_1()
                            .p_8()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(if available && self.audio.blind.enabled {
                                ui.text("暂无字幕；可继续盲听，或点击“管理字幕”退出盲听后生成字幕。", "Puedes seguir escuchando o generar subtítulos desde «Gestionar subtítulos».")
                            } else if available {
                                ui.text("点击上方“生成字幕”开始逐句学习，再点“翻译成中文”添加译文。已有字幕可从“更多”导入。", "Genera subtítulos para estudiar por frases o impórtalos desde «Más». Luego puedes traducirlos.")
                            } else {
                                ui.text("选择练习组和音频后开始学习，也可前往“管理音频”导入材料。", "Elige un grupo y un audio. También puedes importar archivos en «Gestionar audio».")
                            }),
                    )
                })
                .when_some(transcript, |v, transcript| v.child(transcript))
                .when(!practice && self.audio.blind.enabled, |v| v.child(self.blind_panel(cx)))
                .into_any_element()
        };
        let footer = self.audio_study_footer(ui, available, cx);
        div()
            .w_full()
            .flex_1()
            .min_h(px(360.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded_2xl()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(header)
            .child(reading)
            .child(footer)
            .into_any_element()
    }

    fn audio_study_header(
        &self,
        ui: UiLang,
        audios: &[&Row],
        available: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let busy = self.tasks.audio_subtitles.lane.is_running();
        let group_starred = self
            .audio
            .audios
            .iter()
            .filter(|r| {
                text(r, "practice_id") == self.audio.practice_id
                    && self.audio.library.starred.contains(&text(r, "id"))
            })
            .count();
        let current_starred = self.audio.library.starred.contains(&self.audio.current_id);
        let star = design::star_accent(cx);
        let review_label: SharedString = match ui {
            UiLang::Zh => match (self.audio.starred_review, group_starred) {
                (true, 0) => "只看星标 ✓".into(),
                (true, n) => format!("只看星标 · {n} ✓").into(),
                (false, 0) => "只看星标".into(),
                (false, n) => format!("只看星标 ({n})").into(),
            },
            UiLang::Es => match (self.audio.starred_review, group_starred) {
                (true, 0) => "Solo favoritas ✓".into(),
                (true, n) => format!("Solo favoritas · {n} ✓").into(),
                (false, 0) => "Solo favoritas".into(),
                (false, n) => format!("Solo favoritas ({n})").into(),
            },
        };
        let index = audios
            .iter()
            .position(|r| text(r, "id") == self.audio.current_id);
        let previous = index
            .and_then(|i| i.checked_sub(1))
            .map(|i| text(audios[i], "id"));
        let next = index
            .filter(|i| i + 1 < audios.len())
            .map(|i| text(audios[i + 1], "id"));
        let page = index
            .map(|i| format!("{} / {}", i + 1, audios.len()))
            .unwrap_or_else(|| format!("0 / {}", audios.len()));
        let previous_shortcut = if cfg!(target_os = "macos") {
            "⌘←"
        } else {
            "Ctrl+←"
        };
        let next_shortcut = if cfg!(target_os = "macos") {
            "⌘→"
        } else {
            "Ctrl+→"
        };
        let navigation = div()
            .flex()
            .items_center()
            .gap_2()
            .flex_wrap()
            .px_4()
            .py_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .p_1()
                    .rounded_lg()
                    .bg(cx.theme().muted)
                    .child(
                        self.button(
                            "audio-subtitle-mode",
                            ui.text("字幕", "Subtítulos"),
                            Action::AudioBlind(false),
                            cx,
                        )
                        .large()
                        .h_10()
                        .px_5()
                        .selected(!self.audio.blind.enabled)
                        .tooltip(ui.text(
                            "显示字幕并保持当前播放位置（显示模式）",
                            "Mostrar subtítulos desde la posición actual",
                        )),
                    )
                    .child(
                        self.button(
                            "audio-blind-mode",
                            ui.text("盲听", "Escucha sin subtítulos"),
                            Action::AudioBlind(true),
                            cx,
                        )
                        .large()
                        .h_10()
                        .px_5()
                        .selected(self.audio.blind.enabled)
                        .tooltip(ui.text(
                            "隐藏字幕，先听后按需核对（盲听模式）",
                            "Ocultar subtítulos y mostrar las frases a petición",
                        )),
                    ),
            )
            .child(
                self.button(
                    "audio-star",
                    if current_starred { "★" } else { "☆" },
                    Action::AudioStar(self.audio.current_id.clone()),
                    cx,
                )
                .small()
                .ghost()
                .text_color(if current_starred {
                    star
                } else {
                    cx.theme().muted_foreground
                })
                .tooltip(if current_starred {
                    ui.text("取消当前音频的星标", "Quitar la estrella del audio")
                } else {
                    ui.text(
                        "给当前音频加星标，之后重点复习",
                        "Marcar este audio para repasarlo después",
                    )
                })
                .disabled(!available),
            )
            .child(div().w(px(1.)).h(px(16.)).bg(cx.theme().border))
            .child(
                self.button(
                    "audio-starred-review",
                    review_label,
                    Action::AudioStarredReview,
                    cx,
                )
                .small()
                .when(self.audio.starred_review, |b| b.primary())
                .when(!self.audio.starred_review, |b| b.outline())
                .tooltip(if self.audio.starred_review {
                    ui.text(
                        "退出星标筛选，恢复本练习组的全部音频",
                        "Salir del filtro y ver todo el grupo",
                    )
                } else {
                    ui.text(
                        "只显示并切换本练习组的已星标音频",
                        "Ver y cambiar solo los audios destacados de este grupo",
                    )
                })
                .disabled(!self.audio.starred_review && group_starred == 0),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(page),
            )
            .child(
                self.button(
                    "audio-previous",
                    "‹",
                    Action::Audio(previous.clone().unwrap_or_default()),
                    cx,
                )
                .disabled(previous.is_none())
                .tooltip(if ui == UiLang::Zh {
                    format!("上一条音频 · {previous_shortcut}")
                } else {
                    format!("Audio anterior · {previous_shortcut}")
                }),
            )
            .child(
                self.button(
                    "audio-next",
                    "›",
                    Action::Audio(next.clone().unwrap_or_default()),
                    cx,
                )
                .disabled(next.is_none())
                .tooltip(if ui == UiLang::Zh {
                    format!("下一条音频 · {next_shortcut}")
                } else {
                    format!("Audio siguiente · {next_shortcut}")
                }),
            )
            .child(div().flex_1())
            .child(
                self.button(
                    "audio-follow",
                    if self.audio.follow {
                        ui.text("跟随播放 ✓", "Seguir reproducción ✓")
                    } else {
                        ui.text("跟随播放", "Seguir reproducción")
                    },
                    Action::AudioFollow,
                    cx,
                )
                .outline()
                .selected(self.audio.follow)
                .tooltip(if self.audio.follow {
                    ui.text(
                        "字幕会随播放自动滚动；点击关闭",
                        "Los subtítulos se desplazan al reproducir. Haz clic para desactivar.",
                    )
                } else {
                    ui.text(
                        "开启后字幕随播放自动滚动",
                        "Desplaza los subtítulos automáticamente al reproducir",
                    )
                }),
            )
            .when(self.audio.blind.enabled, |v| {
                v.child(
                    self.button(
                        "audio-manage-subtitles",
                        ui.text("管理字幕", "Gestionar subtítulos"),
                        Action::AudioBlind(false),
                        cx,
                    )
                    .outline(),
                )
                .child(self.audio_subtitle_more(available, busy, audios.len(), cx))
            })
            .child(
                self.button(
                    "audio-note",
                    if self.audio.note_open {
                        match (ui, self.audio.annotations.is_empty()) {
                            (UiLang::Zh, true) => "收起笔记".to_string(),
                            (UiLang::Es, true) => "Ocultar notas".to_string(),
                            (UiLang::Zh, false) => {
                                format!("收起笔记 · {}", self.audio.annotations.len())
                            }
                            (UiLang::Es, false) => {
                                format!("Ocultar notas · {}", self.audio.annotations.len())
                            }
                        }
                    } else if self.audio.annotations.is_empty() {
                        ui.text("笔记", "Notas").to_string()
                    } else {
                        match ui {
                            UiLang::Zh => format!("笔记 · {}", self.audio.annotations.len()),
                            UiLang::Es => format!("Notas · {}", self.audio.annotations.len()),
                        }
                    },
                    Action::AudioNote,
                    cx,
                )
                .outline()
                .selected(self.audio.note_open)
                .disabled(self.audio.current_id.is_empty()),
            )
            .child(
                self.button(
                    "audio-manage",
                    ui.text("管理音频", "Gestionar audio"),
                    Action::Page("library".into()),
                    cx,
                )
                .outline(),
            );
        let mut header = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(navigation);
        header = header
            .when(!self.audio.blind.enabled && !self.sense_active(), |v| {
                v.child(self.audio_subtitle_toolbar(audios.len(), cx))
            })
            .when(!self.sense_active(), |v| {
                v.when_some(self.audio_scene_art_card(cx), |v, card| {
                    v.child(div().px_4().pb_3().child(card))
                })
            });
        header
    }

    fn sync_audio_scene_art(&mut self) {
        if self.audio.scene_art_audio_id == self.audio.current_id {
            return;
        }
        self.audio.scene_art_audio_id = self.audio.current_id.clone();
        self.audio.scene_art =
            clarora_gpui::audio_scene_art::load(&self.lib, &self.audio.current_id)
                .ok()
                .flatten()
                .and_then(|art| {
                    let parsed =
                        clarora_gpui::audio_scene_art::parse_safe_pixel_svg(&art.svg).ok()?;
                    Some((art, parsed))
                });
    }

    fn audio_scene_art_card(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.audio.scene_art_open {
            return None;
        }
        let (art, parsed) = self.audio.scene_art.as_ref()?;
        let ui = self.ui_lang;
        let busy = self.tasks.foreground.is_running();
        let keywords = div()
            .flex()
            .flex_wrap()
            .gap_1p5()
            .children(art.keywords.iter().map(|kw| {
                div()
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .bg(cx.theme().background)
                    .border_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .child(if kw.zh.is_empty() {
                        kw.en.clone()
                    } else {
                        format!("{} · {}", kw.en, kw.zh)
                    })
            }));
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .p_3()
                .rounded_xl()
                .bg(cx.theme().muted)
                .border_1()
                .border_color(cx.theme().border)
                .child(
                    div()
                        .w(px(144.))
                        .h(px(108.))
                        .flex_none()
                        .rounded_lg()
                        .border_1()
                        .border_color(cx.theme().border)
                        .overflow_hidden()
                        .child(pixel_art::svg_scene_canvas(parsed.clone()).size_full()),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(180.))
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!("🎨 {}", art.caption)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            self.button(
                                                "audio-scene-art-regen",
                                                ui.text("重绘", "Regenerar"),
                                                Action::AudioSceneArtGenerate,
                                                cx,
                                            )
                                            .xsmall()
                                            .outline()
                                            .disabled(busy),
                                        )
                                        .child(
                                            self.button(
                                                "audio-scene-art-copy",
                                                ui.text("复制 SVG", "Copiar SVG"),
                                                Action::AudioSceneArtCopy,
                                                cx,
                                            )
                                            .xsmall()
                                            .ghost(),
                                        )
                                        .child(
                                            self.button(
                                                "audio-scene-art-hide",
                                                ui.text("收起", "Ocultar"),
                                                Action::AudioSceneArtToggle,
                                                cx,
                                            )
                                            .xsmall()
                                            .ghost(),
                                        )
                                        .child(
                                            self.button(
                                                "audio-scene-art-delete",
                                                ui.text("删除", "Eliminar"),
                                                Action::AudioSceneArtDelete,
                                                cx,
                                            )
                                            .xsmall()
                                            .ghost(),
                                        ),
                                ),
                        )
                        .when(!art.keywords.is_empty(), |v| v.child(keywords)),
                )
                .into_any_element(),
        )
    }

    fn audio_study_transcript(&self, ui: UiLang, cx: &mut Context<Self>) -> AnyElement {
        let transcript = centered_list(
            &self.audio.center,
            self.audio.scroll.clone(),
            self.audio.follow && !self.has_subtitle_selection(),
            self.audio.active,
            cx.processor(move |this, i: usize, _, cx| {
                let Some(cue) = this.audio.cues.get(i) else {
                    return div().into_any_element();
                };
                let active =
                    video_subtitles::active(&this.audio.cues, this.media.snapshot.position)
                        == Some(i);
                if this.audio.blind.enabled {
                    let revealed = this.audio.blind.revealed.as_ref().filter(|r| {
                        r.cue.start == cue.start && r.cue.end == cue.end && r.cue.text == cue.text
                    });
                    let mut word_line = div().flex().flex_wrap().gap_x_1().gap_y_2().items_center();
                    let show_original = revealed.is_some() && !this.audio.blind_chinese;
                    let words = subtitles::words(cue);
                    let no_words = words.is_empty();
                    for (j, word) in words.into_iter().enumerate() {
                        let audio_id = this.audio.current_id.clone();
                        let source_cue = cue.clone();
                        let current = active
                            && word.start <= this.media.snapshot.position
                            && this.media.snapshot.position < word.end;
                        let label = match ui { UiLang::Zh => format!("第 {} 个词，从这里播放", j + 1), UiLang::Es => format!("Palabra {}. Reproducir desde aquí", j + 1) };
                        let mut token = div()
                            .id(("blind-audio-word", i * 100000 + j))
                            .cursor_pointer()
                            .rounded_sm()
                            .px_1()
                            .py_1()
                            .text_size(px(this.audio.font_size as f32))
                            .bg(if current {
                                cx.theme().accent
                            } else {
                                cx.theme().border
                            })
                            .hover(|v| v.bg(cx.theme().accent))
                            .tooltip(move |window, cx| {
                                Tooltip::new(label.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.handle(
                                    Action::AudioBlindRow(
                                        audio_id.clone(),
                                        source_cue.clone(),
                                        Some(j),
                                    ),
                                    window,
                                    cx,
                                );
                            }));
                        if show_original {
                            token = token.child(word.text);
                        } else {
                            token = token
                                .w(px((word.text.chars().count() as f32
                                    * this.audio.font_size as f32
                                    * 0.55
                                    + 8.)
                                    .clamp(24., 280.)))
                                .h(px(this.audio.font_size as f32 + 12.));
                        }
                        word_line = word_line.child(token);
                    }
                    let mut content = div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .py_1()
                        .child(word_line)
                        .when(no_words, |v| {
                            v.child(
                                div()
                                    .w(px(180.))
                                    .h(px(this.audio.font_size as f32 + 4.))
                                    .rounded_sm()
                                    .bg(cx.theme().border),
                            )
                        });
                    if let Some(revealed) = revealed {
                        let chinese = if this.audio.blind_chinese {
                            blind_listening::translation_hint(&revealed.cue)
                        } else {
                            subtitles::languages(std::slice::from_ref(&revealed.cue)).1
                        };
                        if !chinese.is_empty() || this.audio.blind_chinese {
                            content = content.child(
                                div()
                                    .text_size(px((this.audio.font_size as f32 - 2.).max(12.)))
                                    .text_color(cx.theme().muted_foreground)
                                    .whitespace_normal()
                                    .child(if chinese.is_empty() {
                                        ui.text("本句暂无中文", "Esta frase no tiene traducción").into()
                                    } else {
                                        chinese
                                    }),
                            );
                        }
                    } else {
                        content = content.child(
                            div()
                                .w_full()
                                .max_w(px(380.))
                                .h(px((this.audio.font_size as f32 - 2.).max(12.)))
                                .rounded_sm()
                                .bg(cx.theme().border),
                        );
                    }
                    let clicked_audio = this.audio.current_id.clone();
                    let clicked_cue = cue.clone();
                    let reveal_audio = this.audio.current_id.clone();
                    let reveal_cue = cue.clone();
                    return div()
                        .id(("blind-audio-cue", i))
                        .cursor_pointer()
                        .hover(|v| v.bg(cx.theme().accent))
                        .tooltip(move |window, cx| {
                            Tooltip::new(ui.text("左键播放，右键查看／收起这句", "Clic para reproducir y clic derecho para mostrar u ocultar la frase")).build(window, cx)
                        })
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                let is_revealed = reveal_audio == this.audio.current_id
                                    && this.audio.blind.revealed.as_ref().is_some_and(|r| {
                                        r.cue.start == reveal_cue.start
                                            && r.cue.end == reveal_cue.end
                                            && r.cue.text == reveal_cue.text
                                    });
                                this.handle(
                                    if is_revealed {
                                        Action::AudioBlindHide
                                    } else {
                                        Action::AudioBlindRevealCue(
                                            reveal_audio.clone(),
                                            reveal_cue.clone(),
                                        )
                                    },
                                    window,
                                    cx,
                                );
                            }),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.handle(
                                Action::AudioBlindRow(
                                    clicked_audio.clone(),
                                    clicked_cue.clone(),
                                    None,
                                ),
                                window,
                                cx,
                            );
                        }))
                        .w_full()
                        .flex()
                        .gap_3()
                        .px_5()
                        .py_3()
                        .border_l_2()
                        .border_color(if active {
                            cx.theme().primary
                        } else {
                            cx.theme().background
                        })
                        .when(active, |v| v.bg(cx.theme().accent))
                        .child(
                            div()
                                .w(px(40.))
                                .flex_shrink_0()
                                .pt_1()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(clock(cue.start)),
                        )
                        .child(div().flex_1().min_w_0().child(content))
                        .child(
                            this.button(
                                format!("blind-row-reveal-{i}"),
                                if revealed.is_some() {
                                    ui.text("收起", "Ocultar")
                                } else {
                                    ui.text("查看", "Ver")
                                },
                                if revealed.is_some() {
                                    Action::AudioBlindHide
                                } else {
                                    Action::AudioBlindRevealCue(
                                        this.audio.current_id.clone(),
                                        cue.clone(),
                                    )
                                },
                                cx,
                            )
                            .ghost()
                            .disabled(this.audio.blind_pending.is_some()),
                        )
                        .when(revealed.is_some(), |v| {
                            v.child(
                                this.button(
                                    format!("blind-row-copy-{i}"),
                                    ui.text("复制", "Copiar"),
                                    Action::AudioCopySubtitle(
                                        this.audio.current_id.clone(),
                                        Some(cue.clone()),
                                    ),
                                    cx,
                                )
                                .ghost(),
                            )
                        })
                        .into_any_element();
                }
                let (_, translation) = subtitles::languages(std::slice::from_ref(cue));
                let edges = this
                    .audio
                    .clip_mode
                    .then(|| {
                        subtitles::selection_edges(
                            &this.audio.cues,
                            this.media.session.loop_a,
                            this.media.session.loop_b,
                        )
                    })
                    .flatten();
                let (original, _) = subtitles::languages(std::slice::from_ref(cue));
                let word_spans = clarora_gpui::annotations::word_char_spans(&original);
                let skill_flags = if this.audio.blind.enabled {
                    Vec::new()
                } else {
                    this.skill_word_matches(&original)
                };
                let skill_accent = design::skill_accent(cx);
                let cue_marks = this
                    .audio
                    .annotation_placements
                    .get(&i)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let mut line = div().flex().flex_wrap().gap_x_1().gap_y_1().items_center();
                for (j, word) in subtitles::words(cue).into_iter().enumerate() {
                    let current = active
                        && word.start <= this.media.snapshot.position
                        && this.media.snapshot.position < word.end;
                    let marked = this.audio.key_points.iter().find(|p| {
                        p.text.split_whitespace().any(|w| {
                            w.trim_matches(|c: char| !c.is_alphanumeric())
                                .eq_ignore_ascii_case(
                                    word.text.trim_matches(|c: char| !c.is_alphanumeric()),
                                )
                        })
                    });
                    let annotation = cue_marks
                        .iter()
                        .find(|(range, _)| {
                            word_spans.get(j).is_some_and(|span| {
                                span.start < range.end && span.end > range.start
                            })
                        })
                        .and_then(|(_, index)| this.audio.annotations.get(*index));
                    let annotation_id = annotation.map(|annotation| annotation.id.clone());
                    let saved = this.saved_at(true, word.start, word.end);
                    let is_saved = !saved.is_empty();
                    let tip = if let Some(annotation) = annotation {
                        Some(format!(
                            "{}：{}",
                            ui.text("批注", "Nota"),
                            annotation.note.trim()
                        ))
                    } else if is_saved {
                        Some(ui.text("已加入闪卡 · 右键管理收藏复习；左键定位播放或选取片段", "Guardado como tarjeta. Clic para reproducir o seleccionar el fragmento, clic derecho para gestionarlo.").into())
                    } else {
                        marked.map(|p| format!("{} · {}", p.text, p.translation))
                    };
                    let selected = this.audio.clip_mode
                        && this
                            .media
                            .session
                            .loop_a
                            .zip(this.media.session.loop_b)
                            .is_some_and(|(a, b)| word.start < b && word.end > a);
                    let selection_overlap = this
                        .subtitle_text
                        .borrow()
                        .selection_overlaps_word(subtitle_text_ui::Surface::Audio, i, j);
                    let skill_matched = skill_flags.get(j).copied().unwrap_or(false);
                    let menu_saved = saved.clone();
                    let word_el = div()
                        .id(("audio-word", i * 100000 + j))
                        .relative()
                        .when(this.audio.clip_mode, |v| v.py(px(14.)))
                        .text_size(px(this.audio.font_size as f32))
                        .px_0p5()
                        .rounded_sm()
                        .cursor_pointer()
                        .text_color(if current {
                            cx.theme().primary
                        } else {
                            cx.theme().foreground
                        })
                        .when(current || selected, |v| v.bg(cx.theme().accent))
                        .when(is_saved, |v| v.underline().text_color(cx.theme().primary))
                        .when(skill_matched, |v| {
                            v.underline()
                                .text_decoration_2()
                                .text_decoration_color(skill_accent)
                        })
                        .border_b_2()
                        .border_color(gpui::transparent_black())
                        .when(marked.is_some(), |v| v.border_color(rgb(0xd8a947)))
                        .when(annotation_id.is_some(), |v| {
                            v.border_color(design::annotation_accent(cx))
                        })
                        .when_some(tip, |v, tip| {
                            v.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        })
                        .hover(|v| v.bg(cx.theme().accent))
                        .child(this.subtitle_fragment(
                            subtitle_text_ui::Surface::Audio,
                            i,
                            Some(j),
                            cx,
                        ))
                        .when_some(
                            edges.filter(|e| e.start.cue == i && e.start.word == j),
                            |v, e| v.child(clip_selection_ui::text_edge(e.start, true, cx)),
                        )
                        .when_some(
                            edges.filter(|e| e.end.cue == i && e.end.word == j),
                            |v, e| v.child(clip_selection_ui::text_edge(e.end, false, cx)),
                        )
                        .when(is_saved && !selection_overlap, |v| {
                            v.on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.handle(Action::SavedClips(saved.clone()), window, cx);
                                }),
                            )
                        })
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            if this.subtitle_dragged() {
                                cx.stop_propagation();
                                return;
                            }
                            let action = annotation_id
                                .clone()
                                .filter(|_| !this.audio.clip_mode && !event.modifiers().shift)
                                .map(|id| Action::AudioAnnotationView(id, event.position()))
                                .unwrap_or_else(|| {
                                    Action::Word(
                                        word.start,
                                        word.end,
                                        word.text.clone(),
                                        event.modifiers().shift,
                                    )
                                });
                            this.handle(action, window, cx);
                        }));
                    line = line.child(if selection_overlap {
                        word_el
                            .context_menu(subtitle_text_ui::selection_context_menu(
                                ui, menu_saved, cx,
                            ))
                            .into_any_element()
                    } else {
                        word_el.into_any_element()
                    });
                }
                div()
                    .id(("audio-cue", i))
                    .w_full()
                    .flex()
                    .gap_3()
                    .px_5()
                    .py_3()
                    .border_l_2()
                    .border_color(if active {
                        cx.theme().primary
                    } else {
                        cx.theme().background
                    })
                    .child(
                        div()
                            .w(px(40.))
                            .flex_shrink_0()
                            .pt_1()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(clock(cue.start)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(line)
                            .when(!translation.is_empty(), |v| {
                                v.child(
                                    div()
                                        .text_size(px((this.audio.font_size as f32 - 2.).max(12.)))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(this.subtitle_fragment(
                                            subtitle_text_ui::Surface::Audio,
                                            i,
                                            None,
                                            cx,
                                        )),
                                )
                            }),
                    )
                    .into_any_element()
            }),
        )
        .flex_1()
        .min_h_0()
        .w_full();
        transcript.into_any_element()
    }

    fn audio_study_footer(&self, ui: UiLang, available: bool, cx: &mut Context<Self>) -> Div {
        if self.sense_active() {
            return self.audio_sense_groups_footer(ui, available, cx);
        }
        let valid = self.clip_range().is_some();
        let repeat = audio_repeat_controller::MODES
            .into_iter()
            .enumerate()
            .map(|(i, n)| {
                (
                    n.into(),
                    Action::AudioRepeat(i),
                    self.audio.repeat_mode.index() == i,
                    (i == 2 && !valid) || (i >= 5 && self.audio.cues.is_empty()),
                )
            })
            .collect();
        let mut footer = div()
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
                                self.player_icon(
                                    "audio-back5",
                                    "rewind",
                                    match ui {
                                        UiLang::Zh => format!("后退 {SEEK_STEP} 秒"),
                                        UiLang::Es => format!("Retroceder {SEEK_STEP} s"),
                                    },
                                    Action::Seek(-SEEK_STEP),
                                    cx,
                                )
                                .disabled(!available),
                            )
                            .child(
                                self.player_icon(
                                    "audio-play",
                                    "play",
                                    if self.media.snapshot.eof {
                                        ui.text("重播 · 空格", "Volver a reproducir · Espacio")
                                    } else if self.media.snapshot.paused {
                                        ui.text("播放 · 空格", "Reproducir · Espacio")
                                    } else {
                                        ui.text("暂停 · 空格", "Pausar · Espacio")
                                    },
                                    Action::Play,
                                    cx,
                                )
                                .icon(Icon::new(IconName::ChevronDown).path(
                                    if self.media.snapshot.paused {
                                        "ui/play.svg"
                                    } else {
                                        "ui/pause.svg"
                                    },
                                ))
                                .w(px(40.))
                                .h(px(40.))
                                .rounded_full()
                                .primary()
                                .disabled(!available),
                            )
                            .child(
                                self.player_icon(
                                    "audio-forward5",
                                    "forward",
                                    match ui {
                                        UiLang::Zh => format!("前进 {SEEK_STEP} 秒"),
                                        UiLang::Es => format!("Avanzar {SEEK_STEP} s"),
                                    },
                                    Action::Seek(SEEK_STEP),
                                    cx,
                                )
                                .disabled(!available),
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
                            .when(self.audio.repeat_mode.is_sentence(), |v| {
                                v.child(
                                    self.transport_button(
                                        "audio-previous-sentence",
                                        ui.text("上一句", "Frase anterior"),
                                        Action::AudioSentence(-1),
                                        cx,
                                    )
                                    .disabled(!self.audio_seek_step_enabled())
                                    .tooltip(ui.text("上一句字幕 · ←", "Subtítulo anterior · ←")),
                                )
                                .child(
                                    self.transport_button(
                                        "audio-next-sentence",
                                        ui.text("下一句", "Frase siguiente"),
                                        Action::AudioSentence(1),
                                        cx,
                                    )
                                    .disabled(!self.audio_seek_step_enabled())
                                    .tooltip(ui.text("下一句字幕 · →", "Subtítulo siguiente · →")),
                                )
                            })
                            .child(self.player_menu(
                                "audio-repeat",
                                format!("{} ▾", self.audio_repeat_label()),
                                repeat,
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
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        self.button(
                            "audio-clip-mode",
                            if self.audio.clip_mode && !self.audio.blind.enabled {
                                ui.text("截取片段 ✓", "Seleccionar fragmento ✓")
                            } else {
                                ui.text("截取片段", "Seleccionar fragmento")
                            },
                            Action::AudioClipMode,
                            cx,
                        )
                        .small()
                        .selected(self.audio.clip_mode)
                        .disabled(!available || self.audio.blind.enabled),
                    )
                    .when(
                        !self.audio_saved.is_empty() && !self.audio.blind.enabled,
                        |v| {
                            v.child(
                                self.button(
                                    "audio-review",
                                    if self.audio.review.is_some() {
                                        ui.text("复习中 ✓", "Repasando ✓").into()
                                    } else {
                                        match ui {
                                            UiLang::Zh => {
                                                format!("重点句 {}", self.audio_saved.len())
                                            }
                                            UiLang::Es => format!(
                                                "Frase destacada {}",
                                                self.audio_saved.len()
                                            ),
                                        }
                                    },
                                    Action::AudioReview,
                                    cx,
                                )
                                .small()
                                .selected(self.audio.review.is_some())
                                .disabled(!available || self.audio.blind.enabled),
                            )
                        },
                    )
                    .child(
                        self.button(
                            "audio-highlights",
                            if self.audio.key_points.is_empty() {
                                ui.text("✦ 标重点", "✦ Destacar expresiones")
                            } else {
                                ui.text("清除重点", "Borrar marcas")
                            },
                            if self.audio.key_points.is_empty() {
                                Action::Highlight
                            } else {
                                Action::ClearHighlights
                            },
                            cx,
                        )
                        .small()
                        .ghost()
                        .disabled(
                            self.tasks.foreground.is_running()
                                || self.audio.cues.is_empty()
                                || self.audio.blind.enabled,
                        ),
                    ),
            );
        if self.audio.clip_mode && !self.audio.blind.enabled {
            footer = footer.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .rounded_lg()
                    .bg(cx.theme().muted)
                    .border_1()
                    .border_color(cx.theme().border)
                    .px_3()
                    .py_2()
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
                                    .flex_wrap()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        self.button(
                                            "audio-mark-a",
                                            self.study_loop_mark_label(
                                                true,
                                                "A ▶ ",
                                                ui.text("起点", "Inicio"),
                                                clip_clock,
                                            ),
                                            Action::Mark(true),
                                            cx,
                                        )
                                        .small()
                                        .text_color(clip_selection_ui::edge_color(true)),
                                    )
                                    .child(
                                        self.button(
                                            "audio-mark-b",
                                            self.study_loop_mark_label(
                                                false,
                                                "◀ B ",
                                                ui.text("终点", "Fin"),
                                                clip_clock,
                                            ),
                                            Action::Mark(false),
                                            cx,
                                        )
                                        .small()
                                        .text_color(clip_selection_ui::edge_color(false)),
                                    )
                                    .child(
                                        self.button(
                                            "audio-clear-ab",
                                            ui.text("清除", "Borrar"),
                                            Action::VideoClearLoop,
                                            cx,
                                        )
                                        .ghost()
                                        .small(),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .flex_shrink_0()
                                    .child(
                                        self.button(
                                            "audio-clip-editor",
                                            if self.audio.tools_open {
                                                ui.text("收起编辑", "Cerrar edición")
                                            } else {
                                                ui.text("编辑片段", "Editar fragmento")
                                            },
                                            Action::AudioTools,
                                            cx,
                                        )
                                        .small(),
                                    )
                                    .child(
                                        self.button(
                                            "audio-save-clip",
                                            ui.text("保存为闪卡", "Guardar como tarjeta"),
                                            Action::Clip,
                                            cx,
                                        )
                                        .primary()
                                        .small()
                                        .disabled(!valid || self.tasks.foreground.is_running()),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text(
                                "点击单词选片段 · Shift 扩展 · 拖动波形 A/B 调整",
                                "Clic en palabras · Mayús amplía · Arrastra A y B en la onda",
                            )),
                    ),
            );
            if self.audio.tools_open {
                footer = footer.child(self.study_clip_editor_fields(true, "Texto original"));
            }
        }
        footer
    }
    fn card_play_mode_menu(&self, cx: &Context<Self>) -> impl IntoElement {
        use clarora_gpui::flashcard_play_mode::{
            FlashcardPlayMode, MAX_CUSTOM_PASSES, PlaybackChoice,
        };
        let current = self.card_play_mode;
        let zh = matches!(self.ui_lang, UiLang::Zh);
        let learning = current.learning_label(zh);
        let playback = current.playback_label(zh);
        let label = if playback.is_empty() {
            format!("{learning} ▾")
        } else {
            format!("{learning} · {playback} ▾")
        };
        let view = cx.entity().downgrade();
        let focus = self.focus.clone();
        Button::new("card-play-mode")
            .label(label)
            .small()
            .h(px(32.))
            .px_3()
            .outline()
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |mut menu, window, cx| {
                menu = menu.action_context(focus.clone()).min_w(px(230.));
                menu = menu.item(PopupMenuItem::label(if zh {
                    "学习方式"
                } else {
                    "Orden de aprendizaje"
                }));
                for (zh_label, es_label, checked, target) in [
                    (
                        "英中",
                        "EN → ZH",
                        !current.is_chinese_first() && !current.is_blind(),
                        current.with_chinese_first(false),
                    ),
                    (
                        "中英",
                        "ZH → EN",
                        current.is_chinese_first(),
                        current.with_chinese_first(true),
                    ),
                    (
                        "盲听",
                        "A ciegas",
                        current.is_blind(),
                        if current.is_blind() {
                            current
                        } else {
                            FlashcardPlayMode::BlindThenReveal {
                                blind: 2,
                                reveal: 2,
                            }
                        },
                    ),
                ] {
                    menu = menu.item(card_menu_action_item(
                        view.clone(),
                        if zh { zh_label } else { es_label },
                        Action::CardPlayMode(target),
                        checked,
                    ));
                }
                menu = menu.separator();
                if let FlashcardPlayMode::BlindThenReveal { blind, reveal } = current {
                    menu = menu.item(PopupMenuItem::label(if zh {
                        "盲听分段次数"
                    } else {
                        "Pasadas ciegas y con texto"
                    }));
                    for (preset_blind, preset_reveal) in [(2, 2), (3, 3), (2, 1)] {
                        let preset = FlashcardPlayMode::BlindThenReveal {
                            blind: preset_blind,
                            reveal: preset_reveal,
                        };
                        menu = menu.item(card_menu_action_item(
                            view.clone(),
                            if zh {
                                format!("盲听 {preset_blind} + 显字 {preset_reveal}")
                            } else {
                                format!("{preset_blind} ciegas + {preset_reveal} texto")
                            },
                            Action::CardPlayMode(preset),
                            current == preset,
                        ));
                    }
                    let blind_view = view.clone();
                    let blind_max = MAX_CUSTOM_PASSES.saturating_sub(reveal).max(1);
                    menu = menu.submenu(
                        if zh {
                            format!("盲听次数 · {blind}")
                        } else {
                            format!("Pasadas a ciegas · {blind}")
                        },
                        window,
                        cx,
                        move |mut sub, _, _| {
                            for n in 1..=blind_max {
                                let target =
                                    FlashcardPlayMode::BlindThenReveal { blind: n, reveal };
                                sub = sub.item(card_menu_action_item(
                                    blind_view.clone(),
                                    if zh {
                                        format!("盲听 {n} 遍")
                                    } else {
                                        format!("{n} a ciegas")
                                    },
                                    Action::CardPlayMode(target),
                                    n == blind,
                                ));
                            }
                            sub.max_h(px(260.)).scrollable(true)
                        },
                    );
                    let reveal_view = view.clone();
                    let reveal_max = MAX_CUSTOM_PASSES.saturating_sub(blind).max(1);
                    menu = menu.submenu(
                        if zh {
                            format!("显字次数 · {reveal}")
                        } else {
                            format!("Pasadas con texto · {reveal}")
                        },
                        window,
                        cx,
                        move |mut sub, _, _| {
                            for n in 1..=reveal_max {
                                let target =
                                    FlashcardPlayMode::BlindThenReveal { blind, reveal: n };
                                sub = sub.item(card_menu_action_item(
                                    reveal_view.clone(),
                                    if zh {
                                        format!("显字 {n} 遍")
                                    } else {
                                        format!("{n} con texto")
                                    },
                                    Action::CardPlayMode(target),
                                    n == reveal,
                                ));
                            }
                            sub.max_h(px(260.)).scrollable(true)
                        },
                    );
                } else {
                    menu = menu.item(PopupMenuItem::label(if zh {
                        "播放策略"
                    } else {
                        "Estrategia de reproducción"
                    }));
                    let choice = current.playback_choice();
                    for (zh_label, es_label, chosen, choice) in [
                        (
                            "单次",
                            "Una vez",
                            choice == PlaybackChoice::Once,
                            PlaybackChoice::Once,
                        ),
                        (
                            "循环",
                            "Bucle",
                            choice == PlaybackChoice::Loop,
                            PlaybackChoice::Loop,
                        ),
                    ] {
                        menu = menu.item(card_menu_action_item(
                            view.clone(),
                            if zh { zh_label } else { es_label },
                            Action::CardPlayMode(current.with_playback(choice)),
                            chosen,
                        ));
                    }
                    let passes_view = view.clone();
                    let custom_label = current.custom_passes().map_or_else(
                        || {
                            if zh {
                                "自定义次数".to_string()
                            } else {
                                "Pasadas personalizadas".into()
                            }
                        },
                        |n| {
                            if zh {
                                format!("自定义次数 · {n} 遍")
                            } else {
                                format!("Pasadas personalizadas · {n}")
                            }
                        },
                    );
                    menu = menu.submenu(custom_label, window, cx, move |mut sub, _, _| {
                        for n in 2..=MAX_CUSTOM_PASSES {
                            let target = current.with_playback(PlaybackChoice::Passes(n));
                            sub = sub.item(card_menu_action_item(
                                passes_view.clone(),
                                if zh {
                                    format!("{n} 遍")
                                } else {
                                    format!("{n} pasadas")
                                },
                                Action::CardPlayMode(target),
                                current.custom_passes() == Some(n),
                            ));
                        }
                        sub.max_h(px(260.)).scrollable(true)
                    });
                }
                menu
            })
    }

    fn card_video_options_menu(&self, cx: &Context<Self>) -> impl IntoElement {
        let zh = matches!(self.ui_lang, UiLang::Zh);
        let options = vec![
            (
                if zh {
                    "隐藏视频画面"
                } else {
                    "Ocultar imagen del vídeo"
                }
                .to_string(),
                Action::CardVideoPicture,
                self.card_video_hidden,
                false,
            ),
            (
                if zh {
                    "遮挡底部硬字幕"
                } else {
                    "Tapar subtítulos incrustados"
                }
                .to_string(),
                Action::CardVideoMask,
                self.card_video_mask_subtitles,
                false,
            ),
        ];
        self.surface_menu(
            "card-video-options",
            if zh { "画面 ▾" } else { "Vídeo ▾" }.to_string(),
            options,
            cx,
        )
    }

    pub(super) fn audio_seek_step_enabled(&self) -> bool {
        !self.audio.repeat_mode.is_sentence() || !self.audio.cues.is_empty()
    }

    pub(super) fn transport(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        if self.page == "video" {
            return self.video_controls(cx);
        }
        let snapshot = &self.media.snapshot;
        let card = self.current_card();
        let card_active = card.as_ref().is_some_and(|c| {
            matches!(
                self.media.session.owner(),
                Some(PlaybackOwner::Card { kind, id })
                    if c.kind == kind.as_str() && c.id == id.as_str()
            ) && self.media.session.path.as_deref() == Some(Path::new(&c.media))
        });
        let (clip_start, clip_end) = card
            .as_ref()
            .filter(|c| c.end > c.start && c.end > 0.)
            .map(|c| (c.start.max(0.), c.end))
            .unwrap_or((
                0.,
                if card_active {
                    snapshot.duration.max(0.)
                } else {
                    0.
                },
            ));
        let span = (clip_end - clip_start).max(0.);
        let rel_pos = if card_active && span > 0. {
            (snapshot.position - clip_start).clamp(0., span)
        } else {
            0.
        };
        let fraction = if card_active && span > 0. {
            (rel_pos / span).clamp(0., 1.) as f32
        } else {
            0.
        };
        let at_end = card_active && (snapshot.eof || (span > 0. && rel_pos >= span - 0.15));
        let playing = card_active && !snapshot.paused && !snapshot.eof;
        let play_tooltip = if playing {
            ui.text("暂停", "Pausar")
        } else if at_end {
            ui.text("重新播放本卡音频", "Volver a reproducir")
        } else {
            ui.text("播放本卡音频", "Reproducir audio")
        };

        let bounds_cell = self.media.card_bar_bounds.clone();
        let primary = cx.theme().primary;
        let rail_color = cx.theme().border;
        let can_seek = card_active && span > 0.;

        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .px_4()
            .py_2p5()
            .rounded_xl()
            .bg(cx.theme().muted)
            .border_1()
            .border_color(cx.theme().border)
            .child(
                self.transport_button(
                    "card-play",
                    if playing {
                        ui.text("暂停", "Pausar")
                    } else if at_end {
                        ui.text("重播", "Repetir")
                    } else {
                        ui.text("播放", "Reproducir")
                    },
                    Action::Play,
                    cx,
                )
                .icon(Icon::new(IconName::ChevronDown).path(if playing {
                    "ui/pause.svg"
                } else {
                    "ui/play.svg"
                }))
                .h(px(36.))
                .rounded_full()
                .primary()
                .flex_none()
                .tooltip(play_tooltip),
            )
            .child(
                div()
                    .id("card-progress-track")
                    .relative()
                    .flex_1()
                    .min_w(px(120.))
                    .h(px(24.))
                    .when(can_seek, |t| t.cursor_pointer())
                    .child(
                        canvas(
                            move |bounds, _, _| bounds_cell.set(bounds),
                            move |bounds, _, window, _| {
                                let rail_h = px(5.);
                                let rail_y = bounds.top() + (bounds.size.height - rail_h) / 2.;
                                let rail = Bounds::new(
                                    point(bounds.left(), rail_y),
                                    size(bounds.size.width, rail_h),
                                );
                                window.paint_quad(fill(rail, rail_color).corner_radii(px(3.)));
                                if span > 0. {
                                    let fill_w =
                                        (rail.size.width * fraction).clamp(px(0.), rail.size.width);
                                    if fill_w > px(0.) {
                                        window.paint_quad(
                                            fill(
                                                Bounds::new(rail.origin, size(fill_w, rail_h)),
                                                primary,
                                            )
                                            .corner_radii(px(3.)),
                                        );
                                    }
                                    let thumb = px(11.);
                                    let thumb_x = (fill_w - thumb / 2.)
                                        .clamp(px(0.), (rail.size.width - thumb).max(px(0.)));
                                    let thumb_y = bounds.top() + (bounds.size.height - thumb) / 2.;
                                    window.paint_quad(
                                        fill(
                                            Bounds::new(
                                                point(rail.left() + thumb_x, thumb_y),
                                                size(thumb, thumb),
                                            ),
                                            primary,
                                        )
                                        .corner_radii(thumb / 2.),
                                    );
                                }
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            let bounds = this.media.card_bar_bounds.get();
                            if can_seek && bounds.size.width > px(0.) {
                                let ratio = ((event.position.x - bounds.left())
                                    / bounds.size.width)
                                    .clamp(0., 1.);
                                let target = clip_start + f64::from(ratio) * span;
                                this.handle(Action::SeekTo(target), window, cx);
                            }
                        }),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .font_family("ui-monospace")
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{} / {}", clock(rel_pos), clock(span))),
            )
            .child(self.card_play_mode_menu(cx))
            .child(self.study_speed_menu("card-speed", cx))
            .child(self.study_volume_control(
                "card-mute",
                ui.text("静音 / 恢复音量", "Silenciar o activar sonido"),
                false,
                cx,
            ))
            .when(
                card.as_ref()
                    .is_some_and(|card| card.kind == "video" && !card.media.is_empty()),
                |row| {
                    row.child(
                        self.transport_button(
                            "card-captions-toggle",
                            if self.card_captions_enabled {
                                ui.text("字幕：开", "Mostrar subtítulos")
                            } else {
                                ui.text("字幕：关", "Ocultar subtítulos")
                            },
                            Action::CardCaptions,
                            cx,
                        )
                        .selected(self.card_captions_enabled)
                        .tooltip(ui.text(
                            "隐藏或显示视频画面上的卡片字幕",
                            "Mostrar u ocultar los subtítulos de la tarjeta sobre el vídeo",
                        )),
                    )
                    .child(self.card_video_options_menu(cx))
                },
            )
            .into_any_element()
    }
    pub(super) fn tts_panel(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let ready = self.data.tts_ready;
        let voice = tts::VOICES
            .iter()
            .find(|(sid, _)| *sid == self.tts.voice)
            .map(|(_, name)| name.to_string())
            .unwrap_or_else(|| match ui {
                UiLang::Zh => format!("音色 {}", self.tts.voice),
                UiLang::Es => format!("Voz {}", self.tts.voice),
            });
        let mut content = panel(cx)
            .child(div().text_lg().child(ui.text("文字转音频 · Kokoro ONNX", "Texto a voz · Kokoro ONNX")))
            .child(div().text_sm().child(if ready {
                ui.text("中英模型已就绪 · 本机离线生成 WAV 和逐句字幕 · 自动保存到当前练习组", "Modelo chino–inglés listo. Genera WAV y subtítulos sin conexión y los guarda en este grupo.")
            } else {
                ui.text("首次下载约 334 MiB，下载后可离线生成；需安装 clarora-tts 运行程序", "Descarga inicial de unos 334 MiB. Se requiere el motor clarora-tts.")
            }))
            .child(self.field(crate::InputKey::TtsName, ui.text("音频名称（留空自动命名）", "Nombre del audio (opcional)")))
            .child(self.field(crate::InputKey::TtsText, ui.text("要合成的文字", "Texto para sintetizar")))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        self.player_menu(
                            "tts-voice",
                            voice,
                            tts::VOICES
                                .iter()
                                .map(|(sid, name)| {
                                    (
                                        name.to_string(),
                                        Action::TtsVoice(*sid),
                                        *sid == self.tts.voice,
                                        false,
                                    )
                                })
                                .collect(),
                            cx,
                        ),
                    )
                    .child(
                        self.player_menu(
                            "tts-speed",
                            match ui { UiLang::Zh => format!("语速 {:.2}×", self.tts.speed), UiLang::Es => format!("Velocidad {:.2}×", self.tts.speed) },
                            [0.5, 0.75, 1., 1.25, 1.5, 2.]
                                .into_iter()
                                .map(|rate| {
                                    (
                                        format!("{rate:.2}×"),
                                        Action::TtsSpeed(rate),
                                        rate == self.tts.speed,
                                        false,
                                    )
                                })
                                .collect(),
                            cx,
                        ),
                    )
                    .child(
                        self.button(
                            "tts-download",
                            if ready {
                                ui.text("模型已下载", "Modelo descargado")
                            } else {
                                ui.text("下载中英模型", "Descargar modelo chino–inglés")
                            },
                            Action::TtsDownload,
                            cx,
                        )
                        .disabled(ready || self.tasks.models.lane.is_running()),
                    )
                    .child(
                        self.button("tts-generate", ui.text("生成并保存音频", "Generar y guardar audio"), Action::TtsGenerate, cx)
                            .primary()
                            .disabled(
                                !ready
                                    || self.audio.practice_id.is_empty()
                                    || self.tasks.foreground.is_running(),
                            ),
                    ),
            );
        if let Some(row) = &self.tts.last {
            content = content
                .child(div().text_sm().child(match ui {
                    UiLang::Zh => format!("最近生成：{}", text(row, "name")),
                    UiLang::Es => format!("Último audio generado: {}", text(row, "name")),
                }))
                .child(
                    self.button(
                        "tts-play",
                        ui.text("试听 / 开始学习", "Escuchar y estudiar"),
                        Action::TtsPlay,
                        cx,
                    )
                    .disabled(self.tasks.foreground.is_running()),
                );
        }
        content.into_any_element()
    }
}

impl AppView {
    fn audio_review_bar(
        &self,
        review: &crate::app_state::AudioClipReview,
        cx: &Context<Self>,
    ) -> Div {
        let ui = self.ui_lang;
        let total = review.ranges.len();
        let index = review.index.min(total.saturating_sub(1));
        let range = &review.ranges[index];
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_5()
            .py_2()
            .bg(cx.theme().accent)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .child(match ui {
                        UiLang::Zh => format!("重点句 {}/{}", index + 1, total),
                        UiLang::Es => format!("Frase destacada {}/{}", index + 1, total),
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(range.saved.front.clone()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{}–{}",
                        clip_clock(range.start),
                        clip_clock(range.end)
                    )),
            )
            .child(
                self.button(
                    "audio-review-prev",
                    ui.text("上一句", "Frase anterior"),
                    Action::AudioReviewStep(-1),
                    cx,
                )
                .disabled(index == 0),
            )
            .child(
                self.button(
                    "audio-review-next",
                    ui.text("下一句", "Frase siguiente"),
                    Action::AudioReviewStep(1),
                    cx,
                )
                .disabled(index + 1 >= total),
            )
            .child(
                self.button(
                    "audio-review-stop",
                    ui.text("退出复习", "Salir del repaso"),
                    Action::AudioReviewStop,
                    cx,
                )
                .ghost(),
            )
    }
}
