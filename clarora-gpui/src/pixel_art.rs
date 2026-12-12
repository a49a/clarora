//! Native GPUI renderer for sanitized LLM-generated pixel-art SVG memories.
//! Zero external PNG assets, zero WebView, crisp scaling on Retina & standard displays.
use gpui::{Bounds, Hsla, canvas, fill, point, px, rgb, size};

/// Render a sanitized LLM-generated pixel-art SVG (`ParsedSvg`) natively via GPUI quads.
pub fn svg_scene_canvas(parsed: clarora_gpui::audio_scene_art::ParsedSvg) -> gpui::Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let width: f32 = bounds.size.width.into();
            let height: f32 = bounds.size.height.into();
            let sx = (width / parsed.width.max(1.0)).max(0.5);
            let sy = (height / parsed.height.max(1.0)).max(0.5);
            let left: f32 = bounds.left().into();
            let top: f32 = bounds.top().into();
            for rect in &parsed.rects {
                let x0 = (left + rect.x * sx).floor();
                let y0 = (top + rect.y * sy).floor();
                let x1 = (left + (rect.x + rect.w) * sx).ceil();
                let y1 = (top + (rect.y + rect.h) * sy).ceil();
                if x1 <= x0 || y1 <= y0 {
                    continue;
                }
                let mut color: Hsla = rgb(rect.color).into();
                color.a *= rect.opacity;
                window.paint_quad(fill(
                    Bounds::new(point(px(x0), px(y0)), size(px(x1 - x0), px(y1 - y0))),
                    color,
                ));
            }
        },
    )
}
