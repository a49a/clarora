use super::*;
pub(super) fn heading(title: String, subtitle: &'static str, cx: &Context<AppView>) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .pb_5()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .min_w_0()
                .max_w_full()
                .child(div().text_2xl().font_weight(FontWeight::BOLD).child(title))
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(subtitle),
                ),
        )
}
pub(super) fn grid(w: f32) -> (Div, f32) {
    let cols = ((w + 18.) / 215.).floor().clamp(1., 4.);
    let tile = ((w + 18.) / cols).floor() - 18.;
    let grid = div().flex().flex_wrap().gap(px(18.));
    (grid, tile)
}
