//! Shared study-panel controls reused by both the audio and video learning views.
use crate::*;

impl AppView {
    /// Whether the current media session has a valid A–B loop (`loop_b > loop_a`).
    pub(crate) fn study_loop_valid(&self) -> bool {
        self.media
            .session
            .loop_a
            .zip(self.media.session.loop_b)
            .is_some_and(|(a, b)| b > a)
    }

    /// Format the A/B loop marker button label from the active playback session.
    pub(crate) fn study_loop_mark_label(
        &self,
        is_start: bool,
        prefix: &str,
        empty_label: &str,
        format_time: fn(f64) -> String,
    ) -> String {
        let point = if is_start {
            self.media.session.loop_a
        } else {
            self.media.session.loop_b
        };
        format!(
            "{prefix}{}",
            point
                .map(format_time)
                .unwrap_or_else(|| empty_label.to_string())
        )
    }

    /// Shared speed panel used by audio, video and flashcards. The left/right
    /// arrow buttons, slider and keyboard Left/Right arrows adjust the rate by
    /// 0.05×, while preset chips keep the common study speeds one click away.
    pub(crate) fn study_speed_menu(
        &self,
        id: &'static str,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let ui = self.ui_lang;
        let rate = clarora_gpui::media::normalize_rate(self.media.rate);
        let view = cx.entity().downgrade();
        let speed_focus = self.speed_menu_focus.clone();
        let open_focus = self.speed_menu_focus.clone();
        let close_focus = self.speed_menu_focus.clone();
        let root_focus = self.focus.clone();
        let bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let paint_bounds = bounds.clone();
        let down_bounds = bounds.clone();
        let move_bounds = bounds.clone();
        let trigger_variant = if self.page == "listening" || self.page == "library" {
            ButtonCustomVariant::new(cx)
                .foreground(cx.theme().foreground)
                .hover(cx.theme().accent)
                .active(cx.theme().accent)
        } else {
            ButtonCustomVariant::new(cx)
                .foreground(if self.page == "video" {
                    rgb(0xe8f0eb).into()
                } else {
                    cx.theme().foreground
                })
                .hover(if self.page == "video" {
                    rgb(0x303c38).into()
                } else {
                    cx.theme().accent
                })
                .active(if self.page == "video" {
                    rgb(0x41554b).into()
                } else {
                    cx.theme().accent
                })
        };
        let trigger = Button::new(ElementId::Name(id.into()))
            .label(format!("{} ▾", clarora_gpui::media::rate_label(rate)))
            .small()
            .custom(trigger_variant);
        let presets = [0.75, 1., 1.25, 1.5];
        Popover::new(SharedString::from(format!("speed-popover-{id}")))
            .anchor(Anchor::TopRight)
            .trigger(trigger)
            .on_open_change(move |open, window, cx| {
                // Keep focus on the speed panel while it is open. Actions such
                // as Rate normally restore AppView focus for keyboard transport
                // keys; without this, the first Left/Right press would both
                // change speed and steal focus back to timeline seeking.
                if *open {
                    open_focus.focus(window, cx);
                } else if close_focus.contains_focused(window, cx) {
                    root_focus.focus(window, cx);
                }
            })
            .content(move |_, _window, cx| {
                let key_focus = speed_focus.clone();
                let key_view = view.clone();
                let paint_bounds = paint_bounds.clone();
                let down_bounds = down_bounds.clone();
                let move_bounds = move_bounds.clone();
                let dispatch_view = view.clone();
                let dispatch = std::rc::Rc::new(
                    move |action: Action, window: &mut Window, cx: &mut gpui::App| {
                        if let Some(view) = dispatch_view.upgrade() {
                            view.update(cx, |this, cx| this.handle(action, window, cx));
                        }
                    },
                );
                let dispatch_down = dispatch.clone();
                let dispatch_move = dispatch.clone();
                let step_row = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child({
                        let view = view.clone();
                        Button::new("speed-down")
                            .label("←")
                            .small()
                            .w(px(32.))
                            .h(px(32.))
                            .tooltip(ui.text("减速 0.05× · ←", "Reducir 0.05× · ←"))
                            .on_click(move |_, window, cx| {
                                if let Some(view) = view.upgrade() {
                                    view.update(cx, |this, cx| {
                                        let target =
                                            clarora_gpui::media::step_rate(this.media.rate, -1);
                                        this.handle(Action::Rate(target), window, cx)
                                    });
                                }
                            })
                    })
                    .child(
                        div()
                            .id("study-speed-slider")
                            .relative()
                            .flex_1()
                            .h(px(26.))
                            .cursor_pointer()
                            .child(
                                canvas(
                                    move |area, _, _| paint_bounds.set(area),
                                    move |area, _, window, cx| {
                                        let rail_y = area.top() + px(11.);
                                        let rail = Bounds::new(
                                            point(area.left(), rail_y),
                                            size(area.size.width, px(4.)),
                                        );
                                        let fraction = ((rate - clarora_gpui::media::RATE_MIN)
                                            / (clarora_gpui::media::RATE_MAX
                                                - clarora_gpui::media::RATE_MIN))
                                            .clamp(0., 1.)
                                            as f32;
                                        window.paint_quad(
                                            fill(rail, cx.theme().border).corner_radii(px(2.)),
                                        );
                                        let fill_width = (rail.size.width * fraction)
                                            .clamp(px(0.), rail.size.width);
                                        if fill_width > px(0.) {
                                            window.paint_quad(
                                                fill(
                                                    Bounds::new(
                                                        rail.origin,
                                                        size(fill_width, rail.size.height),
                                                    ),
                                                    cx.theme().primary,
                                                )
                                                .corner_radii(px(2.)),
                                            );
                                        }
                                        let thumb = px(13.);
                                        let thumb_x = (fill_width - thumb / 2.)
                                            .clamp(px(0.), (rail.size.width - thumb).max(px(0.)));
                                        window.paint_quad(
                                            fill(
                                                Bounds::new(
                                                    point(
                                                        rail.left() + thumb_x,
                                                        area.top()
                                                            + (area.size.height - thumb) / 2.,
                                                    ),
                                                    size(thumb, thumb),
                                                ),
                                                cx.theme().primary,
                                            )
                                            .corner_radii(thumb / 2.),
                                        );
                                    },
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                move |event: &MouseDownEvent, window, cx| {
                                    let area = down_bounds.get();
                                    if area.size.width > px(0.) {
                                        let ratio = ((event.position.x - area.left())
                                            / area.size.width)
                                            .clamp(0., 1.);
                                        let target = clarora_gpui::media::normalize_rate(
                                            clarora_gpui::media::RATE_MIN
                                                + f64::from(ratio)
                                                    * (clarora_gpui::media::RATE_MAX
                                                        - clarora_gpui::media::RATE_MIN),
                                        );
                                        dispatch_down(Action::Rate(target), window, cx);
                                    }
                                    cx.stop_propagation();
                                },
                            )
                            .on_mouse_move(move |event: &MouseMoveEvent, window, cx| {
                                let area = move_bounds.get();
                                if event.dragging() && area.size.width > px(0.) {
                                    let ratio = ((event.position.x - area.left())
                                        / area.size.width)
                                        .clamp(0., 1.);
                                    let target = clarora_gpui::media::normalize_rate(
                                        clarora_gpui::media::RATE_MIN
                                            + f64::from(ratio)
                                                * (clarora_gpui::media::RATE_MAX
                                                    - clarora_gpui::media::RATE_MIN),
                                    );
                                    dispatch_move(Action::Rate(target), window, cx);
                                }
                            }),
                    )
                    .child({
                        let view = view.clone();
                        Button::new("speed-up")
                            .label("→")
                            .small()
                            .w(px(32.))
                            .h(px(32.))
                            .tooltip(ui.text("加速 0.05× · →", "Aumentar 0.05× · →"))
                            .on_click(move |_, window, cx| {
                                if let Some(view) = view.upgrade() {
                                    view.update(cx, |this, cx| {
                                        let target =
                                            clarora_gpui::media::step_rate(this.media.rate, 1);
                                        this.handle(Action::Rate(target), window, cx)
                                    });
                                }
                            })
                    });
                let mut preset_row = div().flex().items_center().gap_1p5();
                for preset in presets {
                    let view = view.clone();
                    preset_row = preset_row.child(
                        Button::new(SharedString::from(format!(
                            "speed-preset-{}",
                            clarora_gpui::media::rate_preset_label(preset)
                        )))
                        .label(clarora_gpui::media::rate_preset_label(preset))
                        .small()
                        .rounded_full()
                        .px_2()
                        .selected((rate - preset).abs() < 0.001)
                        .on_click(move |_, window, cx| {
                            if let Some(view) = view.upgrade() {
                                view.update(cx, |this, cx| {
                                    this.handle(Action::Rate(preset), window, cx)
                                });
                            }
                        }),
                    );
                }
                div()
                    .id(SharedString::from(format!("speed-menu-{id}")))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .w(px(240.))
                    .track_focus(&key_focus)
                    .key_context("SpeedMenu")
                    .on_key_down(move |event: &KeyDownEvent, window, cx| {
                        if event.keystroke.modifiers.control
                            || event.keystroke.modifiers.alt
                            || event.keystroke.modifiers.platform
                        {
                            return;
                        }
                        let direction = match event.keystroke.key.as_str() {
                            "left" => -1,
                            "right" => 1,
                            _ => return,
                        };
                        if let Some(view) = key_view.upgrade() {
                            view.update(cx, |this, cx| {
                                let target =
                                    clarora_gpui::media::step_rate(this.media.rate, direction);
                                this.handle(Action::Rate(target), window, cx);
                            });
                            cx.stop_propagation();
                        }
                    })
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
                                    .child(ui.text("播放速度", "Velocidad")),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_family("ui-monospace")
                                    .text_color(cx.theme().primary)
                                    .child(clarora_gpui::media::rate_precise_label(rate)),
                            ),
                    )
                    .child(step_row)
                    .child(preset_row)
                    .into_any_element()
            })
    }

    /// Shared mute icon + volume slider cluster used by both audio and video controls.
    pub(crate) fn study_volume_control(
        &self,
        mute_id: &'static str,
        tooltip: impl Into<SharedString>,
        compact: bool,
        cx: &Context<Self>,
    ) -> Div {
        let cluster = if compact {
            div().flex().items_center().gap_1()
        } else {
            div().flex().items_center().gap_2()
        };
        cluster
            .child(self.player_icon(
                mute_id,
                if self.media.volume == 0. {
                    "muted"
                } else {
                    "volume"
                },
                tooltip,
                Action::Mute,
                cx,
            ))
            .child(self.player_volume(cx))
    }

    /// Dedicated `ClipFront` / `ClipBack` clip flashcard editor fields for
    /// audio and video study panels (isolated from flashcard `Front` / `Back`).
    pub(crate) fn study_clip_editor_fields(&self, horizontal: bool, front_es: &'static str) -> Div {
        let ui = self.ui_lang;
        let front = self.field(crate::InputKey::ClipFront, ui.text("片段原文", front_es));
        let back = self.field(
            crate::InputKey::ClipBack,
            ui.text("片段翻译", "Traducción del fragmento"),
        );
        if horizontal {
            div()
                .flex()
                .gap_3()
                .child(div().flex_1().min_w_0().child(front))
                .child(div().flex_1().min_w_0().child(back))
        } else {
            div().flex().flex_col().gap_5().child(front).child(back)
        }
    }
}
