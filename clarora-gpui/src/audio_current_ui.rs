//! The listening focus card stays separate from the scrolling subtitle transcript.
use super::*;

impl AppView {
    pub(super) fn audio_current_cue(
        &self,
        active: Option<usize>,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let active = self.selected_focus_cue().or(active);
        let cue = active.and_then(|index| self.audio.cues.get(index));
        let repeat_phase = active
            .map(|index| self.audio_repeat_phase_for_cue(index))
            .unwrap_or(clarora_gpui::video_repeat::RepeatPhase::Normal);
        let (original, translation) = cue
            .map(|cue| subtitles::languages(std::slice::from_ref(cue)))
            .unwrap_or_else(|| ("·  ·  ·".into(), String::new()));
        let font = f32::from(self.audio.font_size);
        let body_height = (f32::from(window.viewport_size().height) * 0.24).clamp(80., 220.);
        div()
            .id("audio-current-card")
            .mx_4()
            .mt_4()
            .mb_3()
            .min_w_0()
            .flex_shrink_0()
            .rounded_xl()
            .border_1()
            .border_l_4()
            .border_color(cx.theme().primary)
            .bg(cx.theme().background)
            .shadow_md()
            .child(
                div()
                    .px_4()
                    .pt_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded_full()
                            .bg(cx.theme().accent)
                            .text_color(cx.theme().primary)
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(design::icon("listening", cx.theme().primary))
                            .child(if cue.is_some() {
                                ui.text("当前句", "Frase actual")
                            } else {
                                ui.text("等待下一句", "Esperando la próxima frase")
                            }),
                    )
                    .child(div().flex_1())
                    .when_some(cue.zip(active), |v, (cue, index)| {
                        v.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "{} – {}  ·  {} / {}",
                                    clock(cue.start),
                                    clock(cue.end),
                                    index + 1,
                                    self.audio.cues.len()
                                )),
                        )
                    })
                    .child(
                        Button::new("audio-current-close")
                            .icon(Icon::new(IconName::Close).path("ui/close.svg"))
                            .small()
                            .ghost()
                            .w(px(32.))
                            .h(px(32.))
                            .tooltip(ui.text(
                                "关闭当前句，可在“更多”中重新打开",
                                "Oculta la frase actual. Puedes volver a mostrarla desde «Más».",
                            ))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.handle(Action::AudioCurrent, window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .relative()
                    .overflow_hidden()
                    .child(
                        div()
                            .id(("audio-current-content", active.unwrap_or(usize::MAX)))
                            .px_5()
                            .py_3()
                            .h(px((font * 4. + 40.).clamp(112., 180.).min(body_height)))
                            .overflow_y_scroll()
                            .track_scroll(&self.audio.current_scroll)
                            .child(
                                div()
                                    .w_full()
                                    .min_h_full()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .w_full()
                                            .flex_shrink_0()
                                            .max_w(px(1000.))
                                            .min_w_0()
                                            .text_center()
                                            .text_size(px((font + 8.).clamp(24., 36.)))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if cue.is_some() {
                                                cx.theme().foreground
                                            } else {
                                                cx.theme().muted_foreground
                                            })
                                            .child(if let Some((cue, index)) = cue.zip(active) {
                                                match repeat_phase {
                                                    clarora_gpui::video_repeat::RepeatPhase::LeadBlind { current, lead } => {
                                                        div()
                                                            .text_size(px((font + 2.).clamp(18., 24.)))
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child(match ui {
                                                                UiLang::Zh => format!("盲听 {current}/{lead} · 听完前半程后显示字幕"),
                                                                UiLang::Es => format!("Sin subtítulos {current}/{lead}"),
                                                            })
                                                            .into_any_element()
                                                    }
                                                    clarora_gpui::video_repeat::RepeatPhase::LeadChinese { current, lead } => {
                                                        let hint = clarora_gpui::blind_listening::translation_hint(cue);
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .items_center()
                                                            .gap_1()
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(cx.theme().primary)
                                                                    .child(match ui {
                                                                        UiLang::Zh => format!("先中后英 {current}/{lead}"),
                                                                        UiLang::Es => format!("Traducción primero {current}/{lead}"),
                                                                    }),
                                                            )
                                                            .child(if hint.is_empty() {
                                                                ui.text(
                                                                    "本句暂无中文，后半程将显示英文",
                                                                    "Sin traducción; se mostrará el original después",
                                                                )
                                                                .to_string()
                                                            } else {
                                                                hint
                                                            })
                                                            .into_any_element()
                                                    }
                                                    _ => {
                                                        let line = self.marked_cue(
                                                            true,
                                                            index,
                                                            cue,
                                                            (font + 8.).clamp(24., 36.),
                                                            true,
                                                            cx,
                                                        );
                                                        if let Some(hint) =
                                                            self.audio_cue_skill_hint(cue, cx)
                                                        {
                                                            div()
                                                                .w_full()
                                                                .flex()
                                                                .flex_col()
                                                                .items_center()
                                                                .gap_1()
                                                                .child(line)
                                                                .child(hint)
                                                                .into_any_element()
                                                        } else {
                                                            line
                                                        }
                                                    }
                                                }
                                            } else {
                                                div().child(original).into_any_element()
                                            }),
                                    )
                                    .when(
                                        !repeat_phase.masks_english()
                                            && !self.audio.original_subtitles_only
                                            && !translation.is_empty(),
                                        |v| {
                                            v.child(
                                                div()
                                                    .w_full()
                                                    .flex_shrink_0()
                                                    .max_w(px(1000.))
                                                    .min_w_0()
                                                    .text_center()
                                                    .text_size(px((font + 2.).clamp(18., 24.)))
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(self.subtitle_fragment(
                                                        subtitle_text_ui::Surface::Focus,
                                                        active.unwrap_or(0),
                                                        None,
                                                        cx,
                                                    )),
                                            )
                                        },
                                    ),
                            ),
                    )
                    .child(div().absolute().top_0().left_0().size_full().child(
                        Scrollbar::vertical(&self.audio.current_scroll).mode(ScrollbarMode::Always),
                    )),
            )
            .into_any_element()
    }
}
