//! Shared desktop palette and embedded artwork.
use crate::gpui_component::{ActiveTheme, Theme};
use gpui::{prelude::*, *};
use std::borrow::Cow;

pub fn apply(cx: &mut App) {
    let dark = cx.theme().is_dark();
    let (surface, foreground, muted, secondary, border, accent, primary, accent_fg) = if dark {
        // Warm low-saturation graphite charcoal + soft pine sage green:
        // avoids green-cast visual fatigue and neon mint halation on dark surfaces.
        (
            0x1f2321, 0xd4d9d6, 0x272c2a, 0x8f9994, 0x323836, 0x23332d, 0x59a98a, 0x89c4ad,
        )
    } else {
        (
            0xffffff, 0x233b34, 0xf0f4ef, 0x74817a, 0xe2e8df, 0xe2f0e7, 0x26765b, 0x26765b,
        )
    };
    let surface_c: Hsla = rgb(surface).into();
    let foreground_c: Hsla = rgb(foreground).into();
    let muted_c: Hsla = rgb(muted).into();
    let secondary_fg_c: Hsla = rgb(secondary).into();
    let border_c: Hsla = rgb(border).into();
    let accent_c: Hsla = rgb(accent).into();
    let primary_c: Hsla = rgb(primary).into();
    let accent_fg_c: Hsla = rgb(accent_fg).into();
    let primary_hover_c: Hsla = rgb(if dark { 0x6bb89a } else { 0x1e634c }).into();
    let primary_active_c: Hsla = rgb(if dark { 0x4b9679 } else { 0x174d3c }).into();
    let primary_fg_c: Hsla = rgb(if dark { 0x0f1f18 } else { 0xffffff }).into();
    let secondary_hover_c: Hsla = rgb(if dark { 0x303734 } else { 0xe5ece3 }).into();
    let secondary_active_c: Hsla = rgb(if dark { 0x38413d } else { 0xd9e4d7 }).into();
    let rail_c = rail(cx);
    let selection_c = primary_c.opacity(if dark { 0.28 } else { 0.20 });

    Theme::update(cx, |theme| {
        theme.font_size = px(14.);
        theme.radius = px(8.);
        theme.radius_lg = px(16.);

        theme.background = surface_c;
        theme.foreground = foreground_c;
        theme.muted = muted_c;
        theme.muted_foreground = secondary_fg_c;
        theme.border = border_c;
        theme.input = border_c;
        theme.accent = accent_c;
        theme.accent_foreground = accent_fg_c;
        theme.popover = surface_c;
        theme.popover_foreground = foreground_c;

        theme.primary = primary_c;
        theme.primary_hover = primary_hover_c;
        theme.primary_active = primary_active_c;
        theme.primary_foreground = primary_fg_c;

        theme.secondary = muted_c;
        theme.secondary_hover = secondary_hover_c;
        theme.secondary_active = secondary_active_c;
        theme.secondary_foreground = foreground_c;

        // gpui-component 1.0 reads dedicated button_* tokens rather than falling
        // back to primary/secondary directly at render time.
        theme.button = surface_c;
        theme.button_hover = accent_c;
        theme.button_active = muted_c;
        theme.button_foreground = foreground_c;
        theme.button_primary = primary_c;
        theme.button_primary_hover = primary_hover_c;
        theme.button_primary_active = primary_active_c;
        theme.button_primary_foreground = primary_fg_c;
        theme.button_secondary = muted_c;
        theme.button_secondary_hover = secondary_hover_c;
        theme.button_secondary_active = secondary_active_c;
        theme.button_secondary_foreground = foreground_c;
        theme.button_danger = theme.danger;
        theme.button_danger_hover = theme.danger_hover;
        theme.button_danger_active = theme.danger_active;
        theme.button_danger_foreground = theme.danger_foreground;
        theme.button_info = theme.info;
        theme.button_info_hover = theme.info_hover;
        theme.button_info_active = theme.info_active;
        theme.button_info_foreground = theme.info_foreground;
        theme.button_success = theme.success;
        theme.button_success_hover = theme.success_hover;
        theme.button_success_active = theme.success_active;
        theme.button_success_foreground = theme.success_foreground;
        theme.button_warning = theme.warning;
        theme.button_warning_hover = theme.warning_hover;
        theme.button_warning_active = theme.warning_active;
        theme.button_warning_foreground = theme.warning_foreground;

        theme.ring = primary_c;
        theme.caret = accent_fg_c;
        theme.link = accent_fg_c;
        theme.link_hover = primary_hover_c;
        theme.link_active = primary_active_c;
        theme.selection = selection_c;

        theme.progress_bar = primary_c;
        theme.slider_bar = primary_c;
        theme.slider_thumb = surface_c;
        theme.switch = border_c;
        theme.switch_thumb = surface_c;

        theme.group_box = muted_c;
        theme.group_box_foreground = foreground_c;
        theme.title_bar = surface_c;
        theme.title_bar_border = border_c;
        theme.sidebar = rail_c;
        theme.sidebar_foreground = foreground_c;
        theme.sidebar_border = border_c;
        theme.sidebar_accent = accent_c;
        theme.sidebar_accent_foreground = accent_fg_c;
        theme.sidebar_primary = primary_c;
        theme.sidebar_primary_foreground = primary_fg_c;

        theme.colors.list = surface_c;
        theme.list_head = muted_c;
        theme.list_even = surface_c;
        theme.list_hover = accent_c;
        theme.list_active = accent_c;
        theme.list_active_border = primary_c;
        theme.list_highlight_foreground = primary_c;

        theme.table = surface_c;
        theme.table_head = muted_c;
        theme.table_head_foreground = foreground_c;
        theme.table_foot = muted_c;
        theme.table_foot_foreground = foreground_c;
        theme.table_even = surface_c;
        theme.table_hover = accent_c;
        theme.table_active = accent_c;
        theme.table_active_border = primary_c;
        theme.table_row_border = border_c;

        theme.tab = gpui::transparent_black();
        theme.tab_bar = muted_c;
        theme.tab_bar_segmented = muted_c;
        theme.tab_active = surface_c;
        theme.tab_active_foreground = foreground_c;
        theme.tab_foreground = secondary_fg_c;
    });
}
pub fn canvas(cx: &App) -> Hsla {
    rgb(if cx.theme().is_dark() {
        0x161817
    } else {
        0xf6f7f3
    })
    .into()
}
pub fn rail(cx: &App) -> Hsla {
    rgb(if cx.theme().is_dark() {
        0x1b1e1d
    } else {
        0xeef2eb
    })
    .into()
}
/// Warm amber underline for media annotations. Deliberately distinct from the
/// green saved-clip underline and the yellow AI key-point underline, and soft
/// enough for long reading sessions in both themes.
pub fn annotation_accent(cx: &App) -> Hsla {
    rgb(if cx.theme().is_dark() {
        0xd98a4e
    } else {
        0xb26b2a
    })
    .into()
}
/// Purple marker for Learning Skill hints and matched phrase underlines.
pub fn skill_accent(cx: &App) -> Hsla {
    if cx.theme().is_dark() {
        skill_on_dark()
    } else {
        rgb(0x791bc2).into()
    }
}

/// Video captions have a dark backdrop even when the app is in light mode.
pub fn skill_on_dark() -> Hsla {
    rgb(0xd395ff).into()
}
/// Soft warm gold for per-item review stars. Deliberately distinct from the
/// green primary accent (filters and queue toggles) so a starred item reads as
/// a personal mark, not as an active selection.
pub fn star_accent(cx: &App) -> Hsla {
    rgb(if cx.theme().is_dark() {
        0xe5b14a
    } else {
        0xc68416
    })
    .into()
}
pub fn icon(name: &str, color: Hsla) -> Svg {
    svg()
        .path(format!("ui/{name}.svg"))
        .size(px(18.))
        .text_color(color)
}
fn paths(name: &str) -> Option<&'static str> {
    Some(match name {
        "task-spinner" => "<path d='M21 12a9 9 0 1 1-9-9'/>",
        "discover" => "<path d='m12 3 2.4 6.6L21 12l-6.6 2.4L12 21l-2.4-6.6L3 12l6.6-2.4Z'/>",
        "flashcard" => {
            "<rect x='6' y='6' width='15' height='15' rx='3'/><path d='M3 16V5a2 2 0 0 1 2-2h11M10 11h7m-7 5h4'/>"
        }
        "listening" => {
            "<path d='M4 14v-3a8 8 0 0 1 16 0v3'/><rect x='3' y='12' width='4' height='8' rx='2'/><rect x='17' y='12' width='4' height='8' rx='2'/>"
        }
        "video" => "<rect x='3' y='4' width='18' height='16' rx='3'/><path d='m10 8 6 4-6 4Z'/>",
        "sentences" => "<circle cx='10' cy='10' r='7'/><path d='m15 15 6 6M7 8h6m-6 4h4'/>",
        "speaking" => {
            "<rect x='9' y='3' width='6' height='12' rx='3'/><path d='M5 11v1a7 7 0 0 0 14 0v-1M12 19v3m-4 0h8'/>"
        }
        "writing" => "<path d='m15 5 4 4M4 20l4-1L21 6a2.8 2.8 0 0 0-4-4L4 15l-1 6ZM12 21h9'/>",
        "library" => {
            "<path d='M3 8V5a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Zm0 0h18'/>"
        }
        "pdf" => {
            "<path d='M12 5c-3-3-7-3-10-1v15c3-2 7-2 10 1 3-3 7-3 10-1V4c-3-2-7-2-10 1Zm0 0v15'/>"
        }
        "ocr" => {
            "<path d='M8 3H4a1 1 0 0 0-1 1v4m13-5h4a1 1 0 0 1 1 1v4M3 16v4a1 1 0 0 0 1 1h4m8 0h4a1 1 0 0 0 1-1v-4M8 16l4-9 4 9m-6.5-3h5'/>"
        }
        "saved" => "<path d='M6 21V5a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v16l-6-4Z'/>",
        "plan" => {
            "<circle cx='6' cy='18' r='2.2'/><circle cx='18' cy='6' r='2.2'/><path d='M8.2 18H13a3 3 0 0 0 0-6h-2a3 3 0 0 1 0-6h4.8'/>"
        }
        "stats" => "<path d='M4 3v17h17M8 16v-5m5 5V7m5 9V4'/>",
        "meditation" => "<path d='M20 3C10 2 3 6 4 13a7 7 0 0 0 11 6c5-4 4-9 5-16ZM3 22 16 8'/>",
        "settings" => {
            "<path d='M4 6h16M4 12h16M4 18h16'/><circle cx='9' cy='6' r='2' fill='white'/><circle cx='15' cy='12' r='2' fill='white'/><circle cx='8' cy='18' r='2' fill='white'/>"
        }
        "fullscreen" => "<path d='M9 3H3v6m12-6h6v6M3 15v6h6m12-6v6h-6'/>",
        "fullscreen-exit" => "<path d='M3 9h6V3m6 0v6h6M9 21v-6H3m18 0h-6v6'/>",
        "video-panel-open" => {
            "<rect x='3' y='4' width='18' height='16' rx='3'/><path d='M15 4v16M10 9l-3 3 3 3'/>"
        }
        "video-panel-close" => {
            "<rect x='3' y='4' width='18' height='16' rx='3'/><path d='M15 4v16M8 9l3 3-3 3'/>"
        }
        "sidebar-open" => "<path d='M3 4v16M7 6l6 6-6 6m7-12 6 6-6 6' stroke-width='2.5'/>",
        "sidebar-close" => "<path d='M21 4v16M17 6l-6 6 6 6M10 6l-6 6 6 6' stroke-width='2.5'/>",
        "play" => "<path d='m9 5 11 7-11 7Z' fill='black' stroke='none'/>",
        "pause" => "<path d='M8 5v14M16 5v14' stroke-width='4'/>",
        "rewind" => "<path d='M4 8a8 8 0 1 1-1 8M4 3v5h5'/>",
        "forward" => "<path d='M20 8a8 8 0 1 0 1 8m-1-13v5h-5'/>",
        "volume" => "<path d='m11 4-5 4H3v8h3l5 4ZM15 8a6 6 0 0 1 0 8m3-11a10 10 0 0 1 0 14'/>",
        "muted" => "<path d='m11 4-5 4H3v8h3l5 4Zm5 5 6 6m0-6-6 6'/>",
        "arrow" => "<path d='M4 12h16m-6-6 6 6-6 6'/>",
        "check" => "<path d='m5 12 4 4L19 6'/>",
        "history" => "<path d='M3 11a9 9 0 1 1 2.6 7M3 4v7h7m2-5v6l4 2'/>",
        "plus" => "<path d='M12 5v14M5 12h14'/>",
        "assistant-close" => {
            "<rect x='3' y='4' width='18' height='16' rx='2'/><path d='M15 4v16m-8-12 4 4-4 4'/>"
        }
        "close" => "<path d='m6 6 12 12M6 18 18 6'/>",
        "copy" => {
            "<rect x='8' y='8' width='12' height='13' rx='2'/><path d='M15 8V5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h3'/>"
        }
        "bookmark" => "<path d='M6 21V5a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v16l-6-4Z'/>",
        "send" => "<path d='M12 20V4m-6 6 6-6 6 6'/>",
        "audio-group" => {
            "<path d='M3 6a2 2 0 0 1 2-2h5l2.5 3H19a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z'/><path d='M3 10h18'/>"
        }
        "audio-track" => {
            "<path d='M3 10v4m4.5-8v12M12 3v18m4.5-14v10M21 10v4' stroke-width='2.2'/>"
        }
        "chevron-left" => "<path d='m15 6-6 6 6 6' stroke-width='2.2'/>",
        "chevron-right" => "<path d='m9 6 6 6-6 6' stroke-width='2.2'/>",
        "chevron-up" => "<path d='m6 15 6-6 6 6'/>",
        "chevron-down" => "<path d='m6 9 6 6 6-6'/>",
        "sun" => {
            "<circle cx='12' cy='12' r='4'/><path d='M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1 1m12 12 1 1M5 19l1-1M18 6l1-1'/>"
        }
        _ => return None,
    })
}
pub struct Assets;
impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == "branding/clarora-mark.png" {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "../assets/clarora-mark.png"
            ))));
        }
        Ok(path.strip_prefix("ui/").and_then(|p| p.strip_suffix(".svg"))
            .and_then(paths).map(|body| Cow::Owned(format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='black' stroke-width='1.6' stroke-linecap='round' stroke-linejoin='round'>{body}</svg>").into_bytes())))
    }
    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(vec![])
    }
}
