//! Audio workspace renders the current playback and library snapshots.
use super::*;
use clarora_gpui::media::SEEK_STEP;

pub(super) fn card_menu_action_item(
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
        div().flex().flex_col().items_center().gap_4().text_center().p_6().flex_1().justify_center()
            .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child(ui.text("这个练习组还没有可学习的音频", "Este grupo todavía no tiene audios")))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text("可以切换到其他练习组，或导入一段音频。字幕可以稍后生成或导入。", "Cambia de grupo o importa un audio. Puedes añadir subtítulos después.")),
            )
            .child(
                div()
                    .flex()
                    .gap_2().items_center().justify_center()
                    .flex_wrap()
                    .child(
                        self.button(
                            "empty-import-audio",
                            ui.text("导入音频", "Importar audio"),
                            Action::Pick("audio".into()),
                            cx,
                        )
                        .h(px(42.)).px_5().primary(),
                    )
                    .child(
                        self.button(
                            "empty-discover-audio",
                            ui.text("发现公开英语音频", "Explorar pódcasts en inglés"),
                            Action::AudioDiscoverOpen,
                            cx,
                        )
                        .outline()
                        .h(px(42.)),
                    )
                    .child(
                        self.button(
                            "empty-import-audio-directory",
                            ui.text("导入文件夹", "Importar carpeta"),
                            Action::Pick("audio-directory".into()),
                            cx,
                        )
                        .ghost().h(px(42.))
                        .tooltip(ui.text("选择文件夹后可导入当前组或新建练习组，文件名作为音频名", "Importa la carpeta en este grupo o en uno nuevo. Los archivos conservan su nombre.")),
                    )
                    .child(
                        self.button(
                            "empty-manage-audio",
                            ui.text("管理音频", "Gestionar audio"),
                            Action::Page("library".into()),
                            cx,
                        )
                        .ghost().h(px(42.)),
                    ),
            )
            .into_any_element()
    }

    fn audio_selector(
        &self,
        track: bool,
        width: f32,
        title: String,
        options: Vec<MenuOption>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let (id, hint) = if track {
            ("audio-header-current", ui.text("切换音频", "Cambiar audio"))
        } else {
            ("audio-header-group", ui.text("切换练习组", "Cambiar grupo"))
        };
        let button = Button::new(id)
            .ghost()
            .h(px(32.))
            .px_1()
            .accessibility_label(format!("{hint} · {title}"))
            .when(title.chars().count() as f32 * 13. > width - 26., |btn| {
                btn.tooltip(title.clone())
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .max_w(px(width))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .when(track, |v| {
                                v.font_weight(FontWeight::SEMIBOLD).text_size(px(16.))
                            })
                            .when(!track, |v| v.text_color(cx.theme().muted_foreground))
                            .child(title),
                    )
                    .child(Icon::default().path("ui/chevron-down.svg").size(px(13.))),
            );
        let options = options
            .into_iter()
            .map(|(mut name, action, checked, disabled)| {
                if checked {
                    name.push_str(ui.text("  · 当前", "  · Actual"));
                }
                (name, action, checked, disabled)
            })
            .collect();
        self.selection_menu(button, options, Some(width), cx)
            .into_any_element()
    }

    pub(super) fn audio_breadcrumbs(&self, cx: &Context<Self>) -> Div {
        let audios = self.learning_audios();
        let index = audios
            .iter()
            .position(|r| text(r, "id") == self.audio.current_id);
        let slash = || {
            div()
                .text_color(cx.theme().muted_foreground.opacity(0.6))
                .child("/")
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(slash())
            .child(self.audio_group_header_menu(132., cx))
            .when(!audios.is_empty(), |row| {
                row.child(slash())
                    .child(self.audio_current_header_menu(186., &audios, index, cx))
            })
    }

    fn audio_group_header_menu(&self, width: f32, cx: &Context<Self>) -> AnyElement {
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
        self.audio_selector(false, width, group, options, cx)
    }

    fn audio_current_header_menu(
        &self,
        width: f32,
        audios: &[&Row],
        index: Option<usize>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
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
        self.audio_selector(true, width, title, options, cx)
    }

    pub(super) fn current_audio_saved_note(&self) -> String {
        self.audio
            .audios
            .iter()
            .find(|row| text(row, "id") == self.audio.current_id)
            .map(|row| text(row, "note"))
            .unwrap_or_default()
    }

    pub(super) fn sync_saved_audio_note(&mut self, id: &str, note: &str) {
        if let Some(row) = self
            .audio
            .audios
            .iter_mut()
            .find(|row| text(row, "id") == id)
        {
            row.insert("note".into(), Value::String(note.to_string()));
        }
        self.refresh_view_data();
    }

    pub(super) fn save_audio_note_if_dirty(&mut self, cx: &Context<Self>) -> Result<bool> {
        if self.audio.current_id.is_empty() {
            return Ok(false);
        }
        let current = self.value(crate::InputKey::AudioNote, cx);
        if current == self.current_audio_saved_note() {
            return Ok(false);
        }
        let id = self.audio.current_id.clone();
        self.lib.set_audio_note(&id, &current)?;
        self.sync_saved_audio_note(&id, &current);
        Ok(true)
    }

    pub(super) fn append_audio_note_snippet(
        &mut self,
        snippet: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut current = self.value(crate::InputKey::AudioNote, cx);
        if !current.is_empty() && !current.ends_with('\n') && snippet.starts_with("- [") {
            current.push('\n');
        }
        current.push_str(snippet);
        self.set(crate::InputKey::AudioNote, current, window, cx);
        if self.audio.note_preview {
            self.audio.note_preview = false;
            self.audio.note_split = false;
        } else {
            // Stay in edit or split mode; split keeps rendering the live preview.
            self.audio.note_preview = false;
        }
    }

    pub(super) fn audio_note_docked(&self, window: &Window) -> bool {
        if self.audio.note_fullscreen {
            return false;
        }
        let avail =
            f32::from(window.viewport_size().width) - if self.navigation_open { 224. } else { 0. };
        if self.audio.note_split {
            avail >= 1080. && !self.assistant_open
        } else {
            avail >= 960. && !self.assistant_open
        }
    }

    pub(super) fn audio_note_column_width(&self, window: &Window) -> f32 {
        let viewport = f32::from(window.viewport_size().width);
        let avail = viewport - if self.navigation_open { 224. } else { 0. };
        if !self.audio.note_fullscreen && self.audio.note_split {
            if self.audio_note_docked(window) {
                let width = (avail * 0.56).clamp(620., 920.);
                if avail - width >= 400. {
                    return width;
                }
            }
            (viewport - 24.).clamp(620., 960.)
        } else if self.audio_note_docked(window) {
            (avail * 0.45).clamp(440., 680.)
        } else {
            (viewport - 24.).clamp(360., 580.)
        }
    }

    pub(super) fn audio_note_panel(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let fullscreen = self.audio.note_fullscreen;
        let docked = self.audio_note_docked(window);
        let width = self.audio_note_column_width(window);
        let note_font = f32::from(self.audio.note_font_size);
        let audio = self
            .audio
            .audios
            .iter()
            .find(|row| text(row, "id") == self.audio.current_id)
            .map(|row| text(row, "name"))
            .unwrap_or_default();
        let draft = self.value(crate::InputKey::AudioNote, cx);
        let saved = self.current_audio_saved_note();
        let dirty = draft != saved;
        let preview = self.audio.note_preview;
        let split = self.audio.note_split && !preview;
        let has_cues = !self.audio.cues.is_empty();
        let header = div()
            .flex_shrink_0()
            .px_5()
            .py_3p5()
            .border_b_1()
            .border_color(cx.theme().border)
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .min_w_0()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(ui.text("音频笔记", "Notas del audio")),
                    )
                    .when(!audio.is_empty(), |v| {
                        v.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .truncate()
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
                    "audio-note-fullscreen",
                    if fullscreen {
                        ui.text("退出全屏", "Salir de pantalla completa")
                    } else {
                        ui.text("全屏", "Pantalla completa")
                    },
                    Action::AudioNoteFullscreen,
                    cx,
                )
                .ghost()
                .tooltip(if fullscreen {
                    ui.text("返回侧边栏笔记（Esc）", "Volver al panel lateral (Esc)")
                } else {
                    ui.text(
                        "全屏展开大编辑区，方便记录题目、答案与长笔记",
                        "Abrir en pantalla completa para escribir notas largas",
                    )
                }),
            )
            .child(
                self.button(
                    "audio-note-close",
                    ui.text("收起", "Ocultar"),
                    Action::AudioNote,
                    cx,
                )
                .ghost(),
            );
        let note_toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        self.button(
                            "audio-note-mode-edit",
                            ui.text("编辑", "Editar"),
                            Action::AudioNotePreview(false),
                            cx,
                        )
                        .ghost()
                        .small()
                        .selected(!preview && !split),
                    )
                    .child(
                        self.button(
                            "audio-note-mode-split",
                            ui.text("分栏", "Dividir"),
                            Action::AudioNoteSplit,
                            cx,
                        )
                        .ghost()
                        .small()
                        .selected(!preview && split)
                        .tooltip(ui.text(
                            "左编辑、右实时 Markdown 渲染",
                            "Editar a la izquierda y vista previa Markdown a la derecha",
                        )),
                    )
                    .child(
                        self.button(
                            "audio-note-mode-preview",
                            ui.text("阅读", "Leer"),
                            Action::AudioNotePreview(true),
                            cx,
                        )
                        .ghost()
                        .small()
                        .selected(preview),
                    )
                    .child(
                        div()
                            .pl_2()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                self.button(
                                    "audio-note-font-smaller",
                                    "A-",
                                    Action::AudioNoteFontSize(-1),
                                    cx,
                                )
                                .ghost()
                                .xsmall()
                                .disabled(self.audio.note_font_size <= 14),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{}px", self.audio.note_font_size)),
                            )
                            .child(
                                self.button(
                                    "audio-note-font-larger",
                                    "A+",
                                    Action::AudioNoteFontSize(1),
                                    cx,
                                )
                                .ghost()
                                .xsmall()
                                .disabled(self.audio.note_font_size >= 24),
                            ),
                    ),
            )
            .when(!preview, |bar| {
                bar.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            self.button(
                                "audio-note-insert-ts",
                                ui.text("＋时间戳", "+Tiempo"),
                                Action::AudioNoteInsertTimestamp,
                                cx,
                            )
                            .ghost()
                            .small(),
                        )
                        .when(has_cues, |row| {
                            row.child(
                                self.button(
                                    "audio-note-insert-cue",
                                    ui.text("＋当前句", "+Frase"),
                                    Action::AudioNoteInsertCue,
                                    cx,
                                )
                                .ghost()
                                .small(),
                            )
                        }),
                )
            });
        let min_editor_h = if fullscreen { px(520.) } else { px(380.) };
        let note_body: AnyElement = if preview {
            if draft.trim().is_empty() {
                div()
                    .min_h(min_editor_h)
                    .px_4()
                    .py_5()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .text_size(px(note_font))
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "还没有写笔记，切到「编辑」即可记录题目、答案与文稿要点（支持 Markdown）。",
                        "Aún no hay notas. Cambia a Editar para escribir (admite Markdown).",
                    ))
                    .into_any_element()
            } else {
                div()
                    .min_h(min_editor_h)
                    .px_5()
                    .py_4()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary.opacity(0.25))
                    .child(
                        TextView::markdown("audio-note-markdown", draft.clone())
                            .selectable(true)
                            .text_size(px(note_font)),
                    )
                    .into_any_element()
            }
        } else if split {
            let split_width = if fullscreen {
                f32::from(window.viewport_size().width)
            } else {
                width
            };
            let split_horizontal = split_width >= 600.;
            let split_pane_h = if fullscreen {
                px((f32::from(window.viewport_size().height) - 280.).clamp(420., 720.))
            } else if split_horizontal {
                px(420.)
            } else {
                px(300.)
            };
            let editor_pane = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(ui.text("Markdown 编辑", "Edición Markdown")),
                )
                .child(
                    div().w_full().min_w_0().child(
                        Textarea::new(self.inputs.textarea(crate::InputKey::AudioNote))
                            .min_h(split_pane_h)
                            .text_size(px(note_font)),
                    ),
                );
            let preview_content: AnyElement = if draft.trim().is_empty() {
                div()
                    .text_size(px(note_font))
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "支持 # 标题、**加粗**、- 列表、> 引用、代码块等，左侧输入时这里会实时渲染。",
                        "Admite # títulos, **negrita**, - listas, > citas, bloques de código, etc. Se renderiza en vivo mientras escribes a la izquierda.",
                    ))
                    .into_any_element()
            } else {
                div()
                    .w_full()
                    .min_w_0()
                    .child(
                        TextView::markdown("audio-note-markdown-split", draft.clone())
                            .selectable(true)
                            .text_size(px(note_font)),
                    )
                    .into_any_element()
            };
            let preview_pane = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(ui.text("实时预览", "Vista previa")),
                )
                .child(
                    div()
                        .id("audio-note-split-preview-scroll")
                        .w_full()
                        .min_w_0()
                        .h(split_pane_h)
                        .overflow_y_scroll()
                        .px_4()
                        .py_3()
                        .rounded_md()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().secondary.opacity(0.25))
                        .child(preview_content),
                );
            div()
                .w_full()
                .min_w_0()
                .flex()
                .when(split_horizontal, |v| v.flex_row().gap_4())
                .when(!split_horizontal, |v| v.flex_col().gap_3())
                .child(editor_pane)
                .child(preview_pane)
                .into_any_element()
        } else {
            div()
                .min_h(min_editor_h)
                .text_size(px(note_font))
                .child(
                    Textarea::new(self.inputs.textarea(crate::InputKey::AudioNote))
                        .min_h(min_editor_h)
                        .text_size(px(note_font)),
                )
                .into_any_element()
        };
        let scroll_inner = div()
            .w_full()
            .when(fullscreen, |v| {
                v.max_w(px(if split { 1480. } else { 860. })).mx_auto()
            })
            .flex()
            .flex_col()
            .gap_5()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(note_toolbar)
                    .child(note_body),
            )
            .child(self.audio_annotations_section(cx));
        let panel = div()
            .id("audio-note")
            .when(fullscreen, |v| v.absolute().inset_0().w_full())
            .when(!fullscreen && !docked, |v| {
                v.absolute().top_0().right_0().w(px(width)).shadow_lg()
            })
            .when(!fullscreen && docked, |v| v.flex_shrink_0().w(px(width)))
            .h_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .when(!fullscreen, |v| {
                v.border_l_1().border_color(cx.theme().border)
            })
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
                    .child(scroll_inner),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px_5()
                    .py_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(if dirty {
                                cx.theme().primary
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(if dirty {
                                ui.text(
                                    "有未保存修改 · ⌘S / Ctrl+S 保存（收起时自动保存）",
                                    "Cambios sin guardar · ⌘S / Ctrl+S para guardar",
                                )
                            } else {
                                ui.text(
                                    "已保存 · 随备份同步",
                                    "Guardado · incluido en copias de seguridad",
                                )
                            }),
                    )
                    .child(
                        self.button(
                            "audio-save-note",
                            ui.text("保存", "Guardar"),
                            Action::AudioNoteSave,
                            cx,
                        )
                        .primary()
                        .disabled(!dirty || self.tasks.foreground.is_running()),
                    ),
            );
        panel.into_any_element()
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
        let previewing = self.audio_preview_active();
        let discover_open = self.audio.discover.open;
        let avail_w = (f32::from(window.viewport_size().width)
            - if self.navigation_open { 224. } else { 0. }
            - if self.assistant_embedded {
                self.assistant_width
            } else {
                0.
            }
            - if self.audio.note_open && self.audio_note_docked(window) {
                self.audio_note_column_width(window)
            } else {
                0.
            })
        .max(320.);
        if audios.is_empty()
            && !self.sense_active()
            && self.audio.cues.is_empty()
            && !available
            && !previewing
            && !self.audio.starred_review
        {
            return self.podcast_home(avail_w, cx);
        }
        let stacked = avail_w < 860.;
        let study_width = avail_w - if discover_open && !stacked { 410. } else { 0. };
        let header = self.audio_study_header(ui, &audios, available, study_width, cx);
        let active = video_subtitles::active(&self.audio.cues, self.media.snapshot.position);
        let practice = self.sense_active();
        let transcript = if !previewing && !practice && !self.audio.cues.is_empty() {
            Some(self.audio_study_transcript(ui, window, cx))
        } else {
            None
        };
        let reading = if previewing {
            self.audio_preview_stage(cx)
        } else {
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
                .when(audios.is_empty() && !discover_open, |v| {
                    v.child(self.audio_empty_state(cx))
                })
                .when(audios.is_empty() && discover_open, |v| {
                    v.child(
                        div()
                            .flex_1()
                            .p_8()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_3()
                            .text_center()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("在右侧挑选播客并在播放器试听"),
                            )
                            .child(
                                div()
                                    .max_w(px(420.))
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .whitespace_normal()
                                    .child("点击任意节目单集的「试听」，即可直接用下方播放器流式播放与拖动进度条；喜欢的点「导入到组」开始精听。"),
                            ),
                    )
                })
                .when(!practice && !audios.is_empty() && self.audio.cues.is_empty(), |v| {
                    v.child(
                        div()
                            .flex_1()
                            .p_8()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(if available && self.audio.blind.enabled {
                                ui.text("暂无字幕。可以继续盲听，或切到「仅英文」后生成字幕。", "Puedes seguir escuchando o pasar a «Solo inglés» para generar subtítulos.")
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
        let main_column = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(cx.theme().background)
            .child(header)
            .child(reading)
            .child(footer);
        if !discover_open {
            return main_column.w_full().into_any_element();
        }
        let side = div()
            .id("audio-discover-sidebar")
            .when(!stacked, |v| {
                v.w(px(410.))
                    .h_full()
                    .flex_shrink_0()
                    .border_l_1()
                    .border_color(cx.theme().border)
            })
            .when(stacked, |v| {
                v.w_full()
                    .h(px(320.))
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(cx.theme().border)
            })
            .flex()
            .flex_col()
            .overflow_hidden()
            .p_4()
            .bg(cx.theme().background)
            .child(self.audio_discover_panel(cx));
        div()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .when(!stacked, |v| v.flex_row())
            .when(stacked, |v| v.flex_col())
            .overflow_hidden()
            .bg(cx.theme().background)
            .child(main_column)
            .child(side)
            .into_any_element()
    }

    fn audio_study_header(
        &self,
        ui: UiLang,
        audios: &[&Row],
        available: bool,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let discover_btn = self
            .button(
                "audio-discover-toggle",
                ui.text("发现播客", "Explorar pódcasts"),
                Action::AudioDiscoverToggle,
                cx,
            )
            .icon(Icon::default().path("ui/discover.svg").size(px(14.)))
            .outline()
            .selected(self.audio.discover.open)
            .tooltip(ui.text(
                "发现精选英语播客并在播放器中试听，喜欢的再导入精听",
                "Explorar pódcasts en inglés y previsualizarlos en el reproductor",
            ));
        if self.audio_preview_active() {
            let back_label = if audios.is_empty() {
                ui.text("← 返回播客", "← Volver a pódcasts")
            } else {
                ui.text("← 返回学习", "← Volver al estudio")
            };
            let show_title = self
                .audio
                .discover
                .preview_active
                .as_ref()
                .map(|active| active.show_title.clone())
                .unwrap_or_default();
            return div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_3()
                .py_2()
                .border_b_1()
                .border_color(cx.theme().border)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(self.discover_back_button(
                            "audio-preview-stop",
                            back_label,
                            Action::DiscoverStopPreview,
                            cx,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(if show_title.is_empty() {
                                    ui.text("正在试听播客", "Vista previa del pódcast")
                                        .to_string()
                                } else {
                                    format!("试听中 · {show_title}")
                                }),
                        ),
                )
                .child(discover_btn);
        }
        let busy = self.tasks.audio_subtitles.lane.is_running();
        let current_starred = self.audio.library.starred.contains(&self.audio.current_id);
        let star = design::star_accent(cx);
        let index = audios
            .iter()
            .position(|row| text(row, "id") == self.audio.current_id);
        let wide = width >= if matches!(ui, UiLang::Zh) { 730. } else { 925. };
        let title = div()
            .flex()
            .items_center()
            .justify_center()
            .gap_1()
            .child(
                Button::new("audio-prev-track")
                    .icon(Icon::default().path("ui/chevron-left.svg").size(px(18.)))
                    .ghost()
                    .size(px(30.))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.handle(Action::AudioAdjacent(-1), window, cx)
                    }))
                    .tooltip(ui.text("上一条音频", "Audio anterior"))
                    .disabled(index.is_none_or(|i| i == 0)),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{} / {}", index.map_or(0, |i| i + 1), audios.len())),
            )
            .child(
                Button::new("audio-next-track")
                    .icon(Icon::default().path("ui/chevron-right.svg").size(px(18.)))
                    .ghost()
                    .size(px(30.))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.handle(Action::AudioAdjacent(1), window, cx)
                    }))
                    .tooltip(ui.text("下一条音频", "Audio siguiente"))
                    .disabled(index.is_none_or(|i| i + 1 >= audios.len())),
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
            );
        let tools = div()
            .flex()
            .items_center()
            .justify_center()
            .gap_1()
            .flex_wrap()
            .when(!self.sense_active(), |row| {
                row.child(self.audio_learning_mode(available, cx))
            })
            .child({
                let has_summary = !self.current_audio_saved_note().trim().is_empty();
                let ann_count = self.audio.annotations.len();
                let label = if self.audio.note_open {
                    match (ui, ann_count) {
                        (UiLang::Zh, 0) => "收起笔记".to_string(),
                        (UiLang::Es, 0) => "Ocultar notas".to_string(),
                        (UiLang::Zh, n) => format!("收起笔记 · {n}"),
                        (UiLang::Es, n) => format!("Ocultar notas · {n}"),
                    }
                } else {
                    match (ui, has_summary, ann_count) {
                        (UiLang::Zh, false, 0) => "笔记".to_string(),
                        (UiLang::Es, false, 0) => "Notas".to_string(),
                        (UiLang::Zh, true, 0) => "笔记 · 已写".to_string(),
                        (UiLang::Es, true, 0) => "Notas · •".to_string(),
                        (UiLang::Zh, false, n) => format!("笔记 · {n}"),
                        (UiLang::Es, false, n) => format!("Notas · {n}"),
                        (UiLang::Zh, true, n) => format!("笔记 · 已写+{n}"),
                        (UiLang::Es, true, n) => format!("Notas · •+{n}"),
                    }
                };
                self.button("audio-note", label, Action::AudioNote, cx)
                    .ghost()
                    .selected(self.audio.note_open)
                    .disabled(self.audio.current_id.is_empty())
            })
            .when(
                self.audio
                    .library
                    .merges
                    .source_count(&self.audio.current_id)
                    > 0,
                |row| {
                    let count = self
                        .audio
                        .library
                        .merges
                        .flatten_sources(&self.audio.current_id)
                        .0
                        .len();
                    let id = self.audio.current_id.clone();
                    row.child(
                        self.button(
                            "audio-manage-merge",
                            match ui {
                                UiLang::Zh => format!("管理片段 · {count}"),
                                UiLang::Es => format!("Fragmentos · {count}"),
                            },
                            Action::OpenMergeManage(id),
                            cx,
                        )
                        .ghost()
                        .disabled(busy),
                    )
                },
            )
            .when(
                available && !self.audio.blind.enabled && self.audio.cues.is_empty(),
                |row| {
                    row.child(
                        self.button(
                            "audio-generate-subtitles",
                            ui.text("生成字幕", "Generar subtítulos"),
                            Action::Transcribe,
                            cx,
                        )
                        .primary(),
                    )
                },
            )
            .when(
                available
                    && !self.audio.cues.is_empty()
                    && !self.audio.blind.enabled
                    && !self.sense_active(),
                |row| row.child(self.audio_copy_full_button(cx)),
            )
            .child(self.audio_subtitle_more(available, busy, audios.len(), cx));

        let blind = self.audio.blind.enabled;
        let english_only = self.audio.original_subtitles_only;
        let mode_button = |id: &'static str, label: &'static str, active: bool| {
            let button = Button::new(id)
                .small()
                .h(px(28.))
                .when(matches!(ui, UiLang::Zh), |b| b.w(px(76.)));
            if active {
                button.primary().label(format!("✓ {label}"))
            } else {
                button.ghost().label(label)
            }
        };
        let navigation = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap_2()
            .px_3()
            .py_2()
            .child(
                div()
                    .flex()
                    .when(wide, |v| v.flex_1().min_w_0())
                    .child(title),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .p_1()
                    .rounded_lg()
                    .bg(cx.theme().muted)
                    .child(
                        mode_button(
                            "audio-subtitle-mode",
                            ui.text("双语", "Bilingüe"),
                            !blind && !english_only,
                        )
                        .tooltip(ui.text(
                            "显示英文和已有译文",
                            "Mostrar inglés y traducciones disponibles",
                        ))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.audio.original_subtitles_only = false;
                            if this.audio.blind.enabled {
                                this.handle(Action::AudioBlind(false), window, cx);
                            } else {
                                this.subtitle_text.borrow_mut().clear();
                                this.assistant.offer = None;
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        mode_button(
                            "audio-original-mode",
                            ui.text("仅英文", "Solo inglés"),
                            !blind && english_only,
                        )
                        .tooltip(ui.text(
                            "只显示英文，隐藏已有译文",
                            "Mostrar solo inglés y ocultar traducciones",
                        ))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.audio.original_subtitles_only = true;
                            if this.audio.blind.enabled {
                                this.handle(Action::AudioBlind(false), window, cx);
                            } else {
                                this.subtitle_text.borrow_mut().clear();
                                this.assistant.offer = None;
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        mode_button(
                            "audio-blind-mode",
                            ui.text("盲听", "Escucha sin subtítulos"),
                            blind,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.handle(Action::AudioBlind(true), window, cx);
                        }))
                        .tooltip(ui.text(
                            "隐藏字幕，先听后按需核对（盲听模式）",
                            "Ocultar subtítulos y mostrar las frases a petición",
                        )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .when(wide, |v| v.flex_1().min_w_0())
                    .child(tools)
                    .when(self.audio.discover.open, |v| v.child(discover_btn)),
            );
        let mut header = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(navigation);
        header = header.when(!self.sense_active(), |v| {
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

    fn audio_sentence_tools(
        &self,
        i: usize,
        immersive: bool,
        active: bool,
        cx: &Context<Self>,
    ) -> Div {
        let ui = self.ui_lang;
        let cue = &self.audio.cues[i];
        let muted = cx.theme().muted_foreground;
        div()
            .flex()
            .items_center()
            .justify_center()
            .h(px(24.))
            .gap_2()
            .when(immersive, |v| {
                v.child(div().text_xs().text_color(muted).child(clock(cue.start)))
            })
            .when(!self.audio.clip_mode, |v| {
                let saved = self
                    .audio_saved
                    .iter()
                    .filter(|r| {
                        (r.start - cue.start).abs() < 0.05 && (r.end - cue.end).abs() < 0.05
                    })
                    .map(|r| r.saved.clone())
                    .collect::<Vec<_>>();
                let starred = !saved.is_empty();
                v.child(
                    self.button(
                        format!("cue-replay-{i}"),
                        "↻",
                        Action::Word(cue.start, cue.end, String::new(), false),
                        cx,
                    )
                    .ghost()
                    .tooltip(ui.text("重听本句", "Repetir frase")),
                )
                .child(
                    self.button(
                        format!("cue-save-{i}"),
                        if starred { "★" } else { "☆" },
                        if starred {
                            Action::SavedClips(saved)
                        } else {
                            Action::AudioSaveCue(i)
                        },
                        cx,
                    )
                    .ghost()
                    .when(starred, |v| v.text_color(design::star_accent(cx)))
                    .tooltip(if starred {
                        ui.text("管理收藏", "Gestionar guardados")
                    } else {
                        ui.text("收藏本句为闪卡", "Guardar frase como tarjeta")
                    })
                    .disabled(self.tasks.foreground.is_running()),
                )
                .child(
                    Button::new(("cue-note", i))
                        .small()
                        .ghost()
                        .label(ui.text("批注", "Nota"))
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            if let Some(cue) = this.audio.cues.get(i) {
                                let quote = clarora_gpui::annotations::cue_original(cue);
                                if !quote.trim().is_empty() {
                                    let anchor = clarora_gpui::annotations::Anchor {
                                        start: cue.start,
                                        end: cue.end,
                                        cue_text: quote.clone(),
                                        quote,
                                    };
                                    this.start_annotation_editor(
                                        None,
                                        anchor,
                                        Some(event.position()),
                                        window,
                                        cx,
                                    );
                                }
                            }
                        })),
                )
            })
            .when(!active, |v| {
                v.invisible().group_hover("audio-row", |v| v.visible())
            })
    }

    fn audio_reading_transcript(
        &self,
        ui: UiLang,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let paragraphs = group_cues_into_paragraphs(&self.audio.cues);
        let english_only = self.audio.original_subtitles_only;
        let font = f32::from(self.audio.font_size);
        let font_size = px(font);
        let zh_font_size = px((font - 2.).max(13.));
        let muted = cx.theme().muted_foreground;
        let audio_id = self.audio.current_id.clone();
        let title = self
            .audio
            .audios
            .iter()
            .find(|row| text(row, "id") == self.audio.current_id)
            .map(|row| text(row, "title"))
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| ui.text("音频全文", "Transcripción").to_string());
        let full_text = paragraphs
            .iter()
            .map(|p| {
                if english_only || p.chinese.is_empty() {
                    p.english.clone()
                } else {
                    format!("{}\n{}", p.english, p.chinese)
                }
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        let mut column = div()
            .w_full()
            .max_w(px(740.))
            .mx_auto()
            .flex()
            .flex_col()
            .gap_5()
            .pb_10()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .pb_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xl()
                                    .font_weight(FontWeight::BOLD)
                                    .child(title),
                            )
                            .child(
                                self.button(
                                    "audio-reading-copy-all",
                                    ui.text("复制全文", "Copiar texto"),
                                    Action::CopySelection(full_text),
                                    cx,
                                )
                                .ghost(),
                            ),
                    )
                    .child(div().text_xs().text_color(muted).child(match (ui, english_only) {
                        (UiLang::Zh, true) => format!(
                            "纯文本阅读 · 仅英文 · 共 {} 段 · 拖选词句可查词典或问 AI，悬停段落可定位播放",
                            paragraphs.len()
                        ),
                        (UiLang::Zh, false) => format!(
                            "纯文本阅读 · 双语对照 · 共 {} 段 · 拖选词句可查词典或问 AI，悬停段落可定位播放",
                            paragraphs.len()
                        ),
                        (UiLang::Es, true) => format!(
                            "Lectura de texto · Solo inglés · {} párrafos · Selecciona texto para diccionario o IA",
                            paragraphs.len()
                        ),
                        (UiLang::Es, false) => format!(
                            "Lectura de texto · Bilingüe · {} párrafos · Selecciona texto para diccionario o IA",
                            paragraphs.len()
                        ),
                    })),
            );
        for (idx, p) in paragraphs.into_iter().enumerate() {
            let active = self
                .audio
                .active
                .is_some_and(|i| i >= p.start_cue && i <= p.end_cue);
            let start_time = p.start_time;
            let show_zh = !english_only && !p.chinese.is_empty();
            let hint = self.learning_skill_hint(
                &format!("audio-reading-{audio_id}-{idx}"),
                &p.english,
                cx,
            );
            let mut block = div()
                .id(("audio-reading-para", idx))
                .group("audio-reading-para")
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .pl_4()
                .pr_2()
                .py_2()
                .rounded_r_md()
                .border_l_2()
                .border_color(if active {
                    cx.theme().primary
                } else {
                    gpui::transparent_black()
                })
                .when(active, |v| v.bg(cx.theme().accent.opacity(0.35)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .id(("audio-reading-jump", idx))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(if active { cx.theme().primary } else { muted })
                                .when(!active, |v| {
                                    v.opacity(0.35)
                                        .group_hover("audio-reading-para", |v| v.opacity(1.0))
                                })
                                .hover(|v| v.underline())
                                .child(format!("▶ {}", clock(start_time)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.handle(Action::SeekTo(start_time), window, cx);
                                })),
                        )
                        .when_some(hint, |v, hint| v.child(hint)),
                );
            if !p.english.is_empty() {
                block = block.child(
                    TextView::html(
                        SharedString::from(format!("audio-reading-en-{audio_id}-{idx}")),
                        self.skill_marked_paragraph_html(&p.english),
                    )
                    .inline_code_style(self.reading_skill_underline_style(window, font_size, cx))
                    .selectable(true)
                    .text_size(font_size),
                );
            }
            if show_zh {
                block = block.child(
                    div().text_color(muted).child(
                        TextView::html(
                            SharedString::from(format!("audio-reading-zh-{audio_id}-{idx}")),
                            escape_reading_html(&p.chinese),
                        )
                        .selectable(true)
                        .text_size(zh_font_size),
                    ),
                );
            }
            column = column.child(block);
        }
        div()
            .id("audio-reading-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .px_6()
            .py_5()
            .child(column)
            .into_any_element()
    }

    fn audio_study_transcript(
        &self,
        ui: UiLang,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.audio.layout == crate::app_state::AudioLayout::Reading
            && !self.audio.blind.enabled
            && !self.audio.clip_mode
        {
            return self.audio_reading_transcript(ui, window, cx);
        }
        // Do not disable `audio.follow` on pointer/trackpad wheel scroll:
        // users routinely glance up/down during a sentence and expect the next
        // sentence (or seek/step) to re-center automatically. Explicit pause
        // is still available via `Action::AudioFollow`.
        let immersive = self.audio.layout == crate::app_state::AudioLayout::Immersive
            && !self.audio.blind.enabled
            && !self.audio.clip_mode;
        let selecting =
            self.has_subtitle_selection() || self.subtitle_text.borrow().selecting_audio();
        let clip_locked = self.audio.clip_mode;
        let follow = self.audio.follow && !selecting && !clip_locked;
        // Keep row metrics frozen while selecting text, during A-B clipping,
        // or during silent gaps so dragging A/B handles across lines never
        // jumps the transcript vertically.
        let focused = self
            .audio
            .center
            .focused(self.audio.active, !selecting && !clip_locked);
        let transcript=centered_list(
            &self.audio.center,
            self.audio.scroll.clone(),
            follow,
            self.audio.active,
            cx.processor(move |this, i: usize, _, cx| {
                let Some(cue) = this.audio.cues.get(i) else {
                    return div().into_any_element();
                };
                let active = this.audio.active == Some(i);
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
                let repeat_phase = this.audio_repeat_phase_for_cue(i);
                if repeat_phase.masks_english() {
                    let cue_start = cue.start;
                    let body = match repeat_phase {
                        clarora_gpui::video_repeat::RepeatPhase::LeadBlind { current, lead } => {
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().primary)
                                        .child(match ui {
                                            UiLang::Zh => format!("盲听 {current}/{lead}"),
                                            UiLang::Es => {
                                                format!("Sin subtítulos {current}/{lead}")
                                            }
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(px((this.audio.font_size as f32 - 2.).max(13.)))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(ui.text(
                                            "本句字幕暂时隐藏，听完前半程后自动显示",
                                            "Subtítulos ocultos; se mostrarán automáticamente después",
                                        )),
                                )
                                .into_any_element()
                        }
                        clarora_gpui::video_repeat::RepeatPhase::LeadChinese { current, lead } => {
                            let hint = clarora_gpui::blind_listening::translation_hint(cue);
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().primary)
                                        .child(match ui {
                                            UiLang::Zh => format!("先中后英 {current}/{lead}"),
                                            UiLang::Es => {
                                                format!("Traducción primero {current}/{lead}")
                                            }
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(px(this.audio.font_size as f32))
                                        .text_color(if hint.is_empty() {
                                            cx.theme().muted_foreground
                                        } else {
                                            cx.theme().foreground
                                        })
                                        .whitespace_normal()
                                        .child(if hint.is_empty() {
                                            ui.text(
                                                "本句暂无中文，后半程将显示英文",
                                                "Sin traducción; se mostrará el original después",
                                            )
                                            .to_string()
                                        } else {
                                            hint
                                        }),
                                )
                                .into_any_element()
                        }
                        _ => div().into_any_element(),
                    };
                    return div()
                        .id(("audio-cue", i))
                        .w_full()
                        .flex()
                        .gap_3()
                        .px_5()
                        .py_3()
                        .cursor_pointer()
                        .bg(cx.theme().primary.opacity(0.09))
                        .border_l_2()
                        .border_color(cx.theme().primary)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.handle(Action::SeekTo(cue_start), window, cx);
                        }))
                        .child(
                            div()
                                .w(px(40.))
                                .flex_shrink_0()
                                .pt_1()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(clock(cue.start)),
                        )
                        .child(div().flex_1().min_w_0().child(body))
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
                let skill_word_spans = if !skill_flags.is_empty() {
                    clarora_gpui::annotations::word_byte_spans(&original)
                } else {
                    Vec::new()
                };
                let skill_accent = design::skill_accent(cx);
                let cue_marks = this
                    .audio
                    .annotation_placements
                    .get(&i)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let emphasis = immersive && focused == Some(i);
                let font = this.audio.font_size as f32;
                let distant = immersive && focused.is_some_and(|n| n.abs_diff(i) > 1);
                let ink = cx.theme().foreground;
                let muted = cx.theme().muted_foreground;
                let mut line = div().flex().flex_wrap().gap_x_1().gap_y_1().items_center()
                    .when(immersive, |v| v.justify_center())
                    .when(emphasis, |v| v.font_weight(FontWeight::SEMIBOLD));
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
                    let skill_matched = skill_flags.get(j).copied().unwrap_or(false);
                    let skill_word_range = (skill_matched && !this.audio.clip_mode)
                        .then(|| skill_word_spans.get(j).cloned())
                        .flatten();
                    let skill_popover_active = skill_word_range.is_some();
                    let skill_popover_annotation = annotation.map(|ann| {
                        learning_skill_ui::PopoverAnnotation {
                            quote: ann.quote.clone(),
                            note: ann.note.clone(),
                            edit_action: Action::AudioAnnotationEdit(ann.id.clone(), None),
                        }
                    });
                    let hover_bg = if skill_popover_active {
                        skill_accent.opacity(0.18)
                    } else {
                        cx.theme().accent
                    };
                    let word_el = div()
                        .id(("audio-word", i * 100000 + j))
                        .relative()
                        .when(this.audio.clip_mode, |v| v.py(px(14.)))
                        .text_size(px(if emphasis { font + 6. } else { font }))
                        .px_0p5()
                        .rounded_sm()
                        .cursor_pointer()
                        .text_color(if current {
                            cx.theme().primary
                        } else if distant {
                            muted
                        } else if immersive && !active {
                            ink.blend(muted.opacity(0.42))
                        } else {
                            ink
                        })
                        .when(current || selected, |v| v.bg(cx.theme().accent))
                        .when(is_saved, |v| v.underline().text_color(cx.theme().primary))
                        .when(skill_matched, |v| {
                            v.underline()
                                .text_decoration_2()
                                .text_decoration_color(skill_accent)
                                .when(!is_saved && !current, |word| word.text_color(skill_accent))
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
                        .hover(move |v| v.bg(hover_bg))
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
                        .when(is_saved, |v| {
                            v.on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.handle(Action::SavedClips(saved.clone()), window, cx);
                                }),
                            )
                        })
                        .when(!skill_popover_active, |v| {
                            v.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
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
                            }))
                        });
                    if let Some(word_range) = skill_word_range {
                        line = line.child(this.learning_skill_word_popover_with_annotation(
                            format!("audio-list-skill-word-{i}-{j}"),
                            &original,
                            word_range,
                            skill_popover_annotation,
                            word_el,
                            true,
                            cx,
                        ));
                    } else {
                        line = line.child(word_el);
                    }
                }
                let body = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(line)
                    .when(!this.audio.original_subtitles_only && !translation.is_empty(), |v| {
                        v.child(
                            div()
                                .when(immersive, |v| v.text_center())
                                .text_size(px(if emphasis { font } else { (font - 2.).max(12.) }))
                                .text_color(if emphasis { ink.blend(muted.opacity(0.65)) } else { muted })
                                .child(this.subtitle_fragment(subtitle_text_ui::Surface::Audio, i, None, cx)),
                        )
                    })
                    .when(!this.audio.clip_mode, |v| {
                        v.child(this.audio_sentence_tools(i, immersive, active, cx))
                    });
                div()
                    .id(("audio-cue", i))
                    .group("audio-row")
                    .w_full()
                    .flex()
                    .gap_3()
                    .px_4()
                    .py_2()
                    .rounded_xl()
                    .when(!immersive && active, |row| row.bg(cx.theme().primary.opacity(0.09)))
                    .when(!immersive, |v| {
                        v.child(div().w(px(40.)).flex_shrink_0().pt_1().text_xs()
                            .text_color(muted).child(clock(cue.start)))
                    })
                    .child(body)
                    .into_any_element()
            }),
        )
        .flex_1()
        .min_h_0()
        .w_full()
        .max_w(px(760.));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .child(transcript)
            .into_any_element()
    }

    fn audio_study_footer(&self, ui: UiLang, available: bool, cx: &mut Context<Self>) -> Div {
        if self.sense_active() {
            return self.audio_sense_groups_footer(ui, available, cx);
        }
        let valid = self.clip_range().is_some();
        let no_cues = self.audio.cues.is_empty();
        let effective_lead = self.audio_effective_lead_mode();
        let mut repeat_groups = vec![
            (
                ui.text("播放循环", "Repetición").into(),
                [
                    (0, ui.text("不循环", "Sin repetición"), false),
                    (1, ui.text("单曲循环", "Repetir audio"), false),
                    (2, ui.text("A–B 循环", "Repetir A–B"), !valid),
                    (3, ui.text("组内循环", "Repetir grupo"), false),
                    (
                        PlaybackMode::AcrossGroups.index(),
                        ui.text("跨组循环", "Repetir todos los grupos"),
                        false,
                    ),
                    (4, ui.text("单次连播", "Continuo una vez"), false),
                ]
                .into_iter()
                .map(|(i, label, disabled)| {
                    (
                        label.into(),
                        Action::AudioRepeat(i),
                        self.audio.repeat_mode.index() == i,
                        disabled,
                    )
                })
                .collect(),
            ),
            (
                ui.text("逐句重复", "Repetición por frase").into(),
                [
                    (5, ui.text("单句循环", "Repetir frase actual")),
                    (6, ui.text("每句 3 遍", "3 vueltas por frase")),
                    (8, ui.text("每句 4 遍", "4 vueltas por frase")),
                    (7, ui.text("每句 5 遍", "5 vueltas por frase")),
                    (9, ui.text("每句 6 遍", "6 vueltas por frase")),
                ]
                .into_iter()
                .map(|(i, label)| {
                    (
                        label.into(),
                        Action::AudioRepeat(i),
                        self.audio.repeat_mode.index() == i,
                        no_cues,
                    )
                })
                .collect(),
            ),
            (
                ui.text(
                    "前半程字幕 · 后半程跟随顶部",
                    "Primera mitad (en varias vueltas)",
                )
                .into(),
                vec![
                    (
                        ui.text("跟随顶部设置", "Mostrar siempre").into(),
                        Action::AudioRepeatLeadMode(
                            clarora_gpui::video_repeat::RepeatLeadMode::ShowAll,
                        ),
                        effective_lead == clarora_gpui::video_repeat::RepeatLeadMode::ShowAll,
                        false,
                    ),
                    (
                        ui.text("前半程隐藏字幕", "Sin subtítulos → texto").into(),
                        Action::AudioRepeatLeadMode(
                            clarora_gpui::video_repeat::RepeatLeadMode::BlindFirst,
                        ),
                        effective_lead == clarora_gpui::video_repeat::RepeatLeadMode::BlindFirst,
                        false,
                    ),
                    (
                        ui.text("前半程只看译文", "Solo traducción al inicio")
                            .into(),
                        Action::AudioRepeatLeadMode(
                            clarora_gpui::video_repeat::RepeatLeadMode::ChineseFirst,
                        ),
                        effective_lead == clarora_gpui::video_repeat::RepeatLeadMode::ChineseFirst,
                        false,
                    ),
                ],
            ),
        ];
        if self.audio.blind.enabled || self.audio.repeat_mode.sentence_total().is_none() {
            repeat_groups.pop();
        }
        let previewing = self.audio_preview_active();
        let player_ready = available || previewing;
        let mut footer = div()
            .w_full()
            .max_w(px(820.))
            .flex()
            .flex_col()
            .gap_1()
            .px_4()
            .py_3()
            .border_t_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().muted)
            .flex_shrink_0()
            .when(available && !previewing, |v| {
                v.child(self.waveform_view(cx))
            })
            .when(player_ready, |v| v.child(self.video_timeline(cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .flex_1()
                            .min_w(px(162.))
                            .flex_wrap()
                            .child(
                                div()
                                    .text_xs()
                                    .font_family("ui-monospace")
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if player_ready {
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
                            .items_center()
                            .justify_center()
                            .gap_1()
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
                                .disabled(!player_ready),
                            )
                            .when(!previewing && !no_cues, |v| {
                                v.child(
                                    self.transport_button(
                                        "audio-previous-sentence",
                                        "◀︎",
                                        Action::AudioSentence(-1),
                                        cx,
                                    )
                                    .w(px(32.))
                                    .ghost()
                                    .disabled(!self.audio_seek_step_enabled())
                                    .tooltip(ui.text("上一句字幕 · ←", "Subtítulo anterior · ←")),
                                )
                            })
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
                                .disabled(!player_ready),
                            )
                            .when(!previewing && !no_cues, |v| {
                                v.child(
                                    self.transport_button(
                                        "audio-next-sentence",
                                        "▶︎",
                                        Action::AudioSentence(1),
                                        cx,
                                    )
                                    .w(px(32.))
                                    .ghost()
                                    .disabled(!self.audio_seek_step_enabled())
                                    .tooltip(ui.text("下一句字幕 · →", "Subtítulo siguiente · →")),
                                )
                            })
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
                                .disabled(!player_ready),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .flex_1()
                            .min_w(px(162.))
                            .flex_wrap()
                            .when(!previewing, |v| {
                                v.child(self.player_grouped_menu(
                                    "audio-repeat",
                                    format!("{} ▾", self.audio_repeat_label()),
                                    repeat_groups,
                                    cx,
                                ))
                            })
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
                    .justify_center()
                    .when(
                        (!previewing && !self.audio.blind.enabled && !self.audio.cues.is_empty())
                            || (previewing && !self.audio.discover.preview_cues.is_empty()),
                        |row| {
                            let following = if previewing {
                                self.audio.discover.preview_follow
                            } else {
                                self.audio.follow
                            };
                            let btn = self.button(
                                "audio-follow",
                                if following {
                                    ui.text("跟随中", "Siguiendo")
                                } else {
                                    ui.text("回到当前句", "Volver a la frase")
                                },
                                Action::AudioFollow,
                                cx,
                            );
                            row.child(if following {
                                btn.ghost().selected(true)
                            } else {
                                btn.outline()
                            })
                        },
                    )
                    .when(!previewing, |row| {
                        row.child(self.sleep_timer_menu("audio-sleep-timer", cx))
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
                    })
                    .when(
                        !previewing && !self.audio_saved.is_empty() && !self.audio.blind.enabled,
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
        div()
            .flex()
            .justify_center()
            .flex_shrink_0()
            .bg(cx.theme().muted)
            .child(footer)
    }
    pub(super) fn card_play_mode_menu(&self, cx: &Context<Self>) -> impl IntoElement {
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
            .when(self.page != "flashcard", |row| {
                row.child(self.card_play_mode_menu(cx))
            })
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

struct AudioReadingParagraph {
    start_cue: usize,
    end_cue: usize,
    start_time: f64,
    english: String,
    chinese: String,
}

fn ends_sentence(text: &str) -> bool {
    let trimmed = text.trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | '”' | '’' | ')' | '）' | ']')
    });
    trimmed.ends_with(['.', '?', '!', '。', '？', '！'])
}

fn append_reading_piece(dst: &mut String, piece: &str, cjk_join: bool) {
    let piece = piece.trim();
    if piece.is_empty() {
        return;
    }
    if !dst.is_empty() {
        let needs_space = if cjk_join {
            dst.chars()
                .last()
                .is_some_and(|c| c.is_ascii_alphanumeric())
                && piece
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric())
        } else {
            true
        };
        if needs_space {
            dst.push(' ');
        }
    }
    dst.push_str(piece);
}

fn group_cues_into_paragraphs(cues: &[subtitles::Cue]) -> Vec<AudioReadingParagraph> {
    let mut paragraphs = Vec::new();
    let mut current: Option<AudioReadingParagraph> = None;
    for (idx, cue) in cues.iter().enumerate() {
        let (en, zh) = subtitles::languages(std::slice::from_ref(cue));
        let en = en.trim();
        let zh = zh.trim();
        if en.is_empty() && zh.is_empty() {
            continue;
        }
        let para = current.get_or_insert_with(|| AudioReadingParagraph {
            start_cue: idx,
            end_cue: idx,
            start_time: cue.start,
            english: String::new(),
            chinese: String::new(),
        });
        para.end_cue = idx;
        append_reading_piece(&mut para.english, en, false);
        append_reading_piece(&mut para.chinese, zh, true);

        let next_gap = cues
            .get(idx + 1)
            .map(|next| next.start - cue.end)
            .unwrap_or(0.0);
        let en_chars = para.english.chars().count();
        let should_break =
            next_gap >= 1.8 || (en_chars >= 320 && ends_sentence(en)) || en_chars >= 600;
        if should_break && let Some(finished) = current.take() {
            paragraphs.push(finished);
        }
    }
    if let Some(finished) = current {
        paragraphs.push(finished);
    }
    paragraphs
}

fn escape_reading_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    out.push_str("<p>");
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("<br/>"),
            _ => out.push(ch),
        }
    }
    out.push_str("</p>");
    out
}
