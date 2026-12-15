//! Daily study roadmap view (`"plan"` page).
use super::*;
use clarora_gpui::study_plan::{
    MaterialRef, NextTarget, PlanChapter, PlanGoal, PlanItem, PlanStation, StudyPlan,
    display_title, format_daily_hours, parse_daily_hours,
};
use gpui_component::StyledExt;
use std::ops::Range;

#[derive(Clone, Debug)]
pub(crate) enum Command {
    SelectPlan(String),
    SelectChapter(usize),
    SelectStation(usize),
    SelectDay(usize, usize),
    ToggleItem(String),
    EditStation(bool),
    SetBudget(u16),
    OpenRef(MaterialRef),
    ToggleCreate(bool),
    SelectTemplate(String),
    SetDraftMinutes(u16),
    ToggleSource(u8),
    GenerateOffline,
    GenerateAi,
    DeleteActive,
}

fn truncate_chars(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        text.to_owned()
    } else {
        text.chars().take(max).collect()
    }
}

fn station_title(ui: UiLang, station: &PlanStation, timed_v2: bool) -> String {
    if timed_v2 {
        return station.title.clone();
    }
    let title = station.title.trim();
    if station.is_capstone
        && (title.contains("灯塔") || title.to_ascii_lowercase().contains("faro"))
    {
        return ui.text("章末复盘", "Repaso del capítulo").to_string();
    }
    station.title.clone()
}

fn station_status(ui: UiLang, station: &PlanStation, active: bool) -> String {
    if station.is_done() {
        match ui {
            UiLang::Zh => "已完成".into(),
            UiLang::Es => "Completada".into(),
        }
    } else if active {
        match ui {
            UiLang::Zh => "当前学习".into(),
            UiLang::Es => "En curso".into(),
        }
    } else {
        match ui {
            UiLang::Zh => "后续".into(),
            UiLang::Es => "Pendiente".into(),
        }
    }
}

#[derive(Clone, Copy)]
struct RouteNode {
    chapter: usize,
    station: usize,
    day: usize,
    capstone: bool,
    done: bool,
    x: f32,
    y: f32,
}

#[derive(Clone, Copy)]
struct RouteRow {
    chapter: usize,
    label_y: f32,
}

struct RouteMap {
    rows: Vec<RouteRow>,
    nodes: Vec<RouteNode>,
    edges: Vec<(usize, usize)>,
    height: f32,
}

#[derive(Clone, Copy)]
struct AtlasPalette {
    bg: Hsla,
    future: Hsla,
    border: Hsla,
    ink: Hsla,
    muted: Hsla,
    jade: Hsla,
    gold: Hsla,
}

impl AtlasPalette {
    fn new() -> Self {
        Self {
            bg: rgb(0x0b1729).into(),
            future: rgb(0x182e45).into(),
            border: rgb(0x47647d).into(),
            ink: rgb(0xcddfec).into(),
            muted: rgb(0x99b5c9).into(),
            jade: rgb(0x6ce4c1).into(),
            gold: rgb(0xffd078).into(),
        }
    }
}

fn layer_pattern(stations: usize) -> Vec<usize> {
    match stations {
        0 => Vec::new(),
        1 => vec![1],
        2 => vec![1, 1],
        3 => vec![1, 1, 1],
        4 => vec![1, 2, 1],
        5 => vec![1, 2, 1, 1],
        6 => vec![1, 2, 1, 1, 1],
        7 => vec![1, 2, 1, 2, 1],
        count => vec![1; count],
    }
}

fn build_route_map(plan: &StudyPlan) -> RouteMap {
    let row_count = plan.chapters.len().max(1);
    let row_height = 101.0_f32;
    let top = 58.0_f32;
    let bottom = 51.0_f32;
    let height = top + (row_count.saturating_sub(1) as f32) * row_height + bottom;
    let x_lo = 0.24_f32;
    let x_hi = 0.91_f32;
    let patterns: Vec<Vec<usize>> = plan
        .chapters
        .iter()
        .map(|chapter| layer_pattern(chapter.stations.len()))
        .collect();
    let max_columns = patterns.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let step = if max_columns > 1 {
        (x_hi - x_lo) / (max_columns - 1) as f32
    } else {
        0.0
    };
    let mut rows = Vec::with_capacity(plan.chapters.len());
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut day = 0usize;
    let mut previous_last: Option<usize> = None;
    for (chapter_idx, pattern) in patterns.iter().enumerate() {
        let dir = if chapter_idx % 2 == 0 { 1.0 } else { -1.0 };
        let y = top + chapter_idx as f32 * row_height;
        rows.push(RouteRow {
            chapter: chapter_idx,
            label_y: (y - 14.0).max(2.0) / height,
        });
        let start_x = if dir > 0.0 { x_lo } else { x_hi };
        let mut first_node: Option<usize> = None;
        let mut previous_layer: Range<usize> = 0..0;
        let mut station_idx = 0usize;
        for (layer_idx, count) in pattern.iter().enumerate() {
            let x = start_x + dir * layer_idx as f32 * step;
            let layer_start = nodes.len();
            for slot in 0..*count {
                day += 1;
                let offset = if *count <= 1 {
                    0.0
                } else if *count == 2 {
                    if slot == 0 { -26.0 } else { 26.0 }
                } else {
                    (slot as f32 - (*count as f32 - 1.0) / 2.0) * 26.0
                };
                let index = nodes.len();
                let station = &plan.chapters[chapter_idx].stations[station_idx];
                nodes.push(RouteNode {
                    chapter: chapter_idx,
                    station: station_idx,
                    day,
                    capstone: station.is_capstone,
                    done: station.is_done(),
                    x,
                    y: (y + offset) / height,
                });
                first_node.get_or_insert(index);
                station_idx += 1;
            }
            let layer = layer_start..nodes.len();
            for from in previous_layer.clone() {
                for to in layer.clone() {
                    edges.push((from, to));
                }
            }
            previous_layer = layer;
        }
        if let (Some(from), Some(to)) = (previous_last, first_node) {
            edges.push((from, to));
        }
        previous_last = previous_layer.next_back().or(previous_last);
    }
    RouteMap {
        rows,
        nodes,
        edges,
        height,
    }
}

fn row_progress_label(ui: UiLang, chapter: &PlanChapter, timed_v2: bool) -> (String, String) {
    let done = chapter.done_stations();
    let total = chapter.stations.len();
    let stamp = if chapter.is_done() { " ✓" } else { "" };
    let heading = match (ui, timed_v2) {
        (UiLang::Zh, true) => format!("第 {} 周", chapter.index),
        (UiLang::Es, true) => format!("Sem. {}", chapter.index),
        (UiLang::Zh, false) => format!("第 {} 章", chapter.index),
        (UiLang::Es, false) => format!("Cap. {}", chapter.index),
    };
    (heading, format!("{done}/{total}{stamp}"))
}

fn focus_text(chapter: &PlanChapter) -> Option<String> {
    let focus = chapter.focus.trim();
    if focus.is_empty() {
        return None;
    }
    let n = chapter.stations.len();
    let m = chapter.total_minutes();
    let zh_suffix = format!("。{n} 天 · 预计 {m} 分钟 · 最后一天为周复盘。");
    if let Some(theme) = focus
        .strip_prefix("本周目标：")
        .and_then(|rest| rest.strip_suffix(zh_suffix.as_str()))
    {
        return Some(theme.to_string());
    }
    let es_suffix = format!(". {n} días · ~{m} min estimados · el último día es repaso semanal.");
    if let Some(theme) = focus
        .strip_prefix("Objetivo semanal: ")
        .and_then(|rest| rest.strip_suffix(es_suffix.as_str()))
    {
        return Some(theme.to_string());
    }
    Some(focus.to_string())
}

fn route_point(bounds: &Bounds<Pixels>, x: f32, y: f32) -> Point<Pixels> {
    point(
        bounds.left() + bounds.size.width * x,
        bounds.top() + bounds.size.height * y,
    )
}

fn build_route_path(
    bounds: &Bounds<Pixels>,
    nodes: &[RouteNode],
    edges: &[(usize, usize)],
    width: Pixels,
    lit_through: Option<usize>,
) -> Option<gpui::Path<Pixels>> {
    if edges.is_empty() {
        return None;
    }
    let mut builder = PathBuilder::stroke(width);
    let mut drew = false;
    for &(from, to) in edges {
        if lit_through.is_some_and(|limit| to > limit) {
            continue;
        }
        let (Some(a), Some(b)) = (nodes.get(from), nodes.get(to)) else {
            continue;
        };
        builder.move_to(route_point(bounds, a.x, a.y));
        builder.line_to(route_point(bounds, b.x, b.y));
        drew = true;
    }
    if !drew {
        return None;
    }
    builder.build().ok()
}

fn paint_route_map(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    nodes: &[RouteNode],
    edges: &[(usize, usize)],
    prefix_done: usize,
    palette: &AtlasPalette,
) {
    if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
        return;
    }
    let texture = palette.ink.opacity(0.32);
    for index in 0..36 {
        let fx = (index as f32 * 0.618_034) % 1.0;
        let fy = (index as f32 * 0.743_129 + 0.17) % 1.0;
        let x = bounds.left() + bounds.size.width * (0.035 + fx * 0.93);
        let y = bounds.top() + bounds.size.height * (0.06 + fy * 0.88);
        let diameter = if index % 9 == 0 { 1.8 } else { 1.0 };
        window.paint_quad(
            fill(
                Bounds::new(point(x, y), size(px(diameter), px(diameter))),
                texture,
            )
            .corner_radii(px(diameter / 2.)),
        );
        if index % 7 == 0 {
            let glint = palette.ink.opacity(0.30);
            window.paint_quad(fill(
                Bounds::new(point(x - px(2.6), y), size(px(6.2), px(0.7))),
                glint,
            ));
            window.paint_quad(fill(
                Bounds::new(point(x, y - px(2.6)), size(px(0.7), px(6.2))),
                glint,
            ));
        }
    }

    if let Some(path) = build_route_path(&bounds, nodes, edges, px(1.5), None) {
        window.paint_path(path, palette.border);
    }
    if let Some(path) = build_route_path(&bounds, nodes, edges, px(7.), Some(prefix_done)) {
        window.paint_path(path, palette.jade.opacity(0.12));
    }
    if let Some(path) = build_route_path(&bounds, nodes, edges, px(2.4), Some(prefix_done)) {
        window.paint_path(path, palette.jade);
    }

    // Only mark the handoff between rows. A short legacy chapter may exit diagonally.
    for &(from, to) in edges {
        let (a, b) = (nodes[from], nodes[to]);
        if a.chapter == b.chapter || (a.x - b.x).abs() > f32::EPSILON {
            continue;
        }
        let mid = route_point(&bounds, a.x, (a.y + b.y) * 0.5);
        let mut arrow = PathBuilder::stroke(px(2.));
        arrow.move_to(mid + point(px(-4.), px(-3.)));
        arrow.line_to(mid + point(px(0.), px(1.)));
        arrow.line_to(mid + point(px(4.), px(-3.)));
        if let Ok(path) = arrow.build() {
            window.paint_path(
                path,
                if to <= prefix_done {
                    palette.jade
                } else {
                    palette.muted
                },
            );
        }
    }
    for node in nodes.iter().filter(|node| node.capstone) {
        let center = route_point(&bounds, node.x, node.y);
        let mut frame = PathBuilder::stroke(px(1.4));
        let radius = px(24.);
        frame.move_to(center - point(px(0.), radius));
        frame.line_to(center + point(radius, px(0.)));
        frame.line_to(center + point(px(0.), radius));
        frame.line_to(center - point(radius, px(0.)));
        frame.close();
        if let Ok(path) = frame.build() {
            window.paint_path(
                path,
                if node.done {
                    palette.jade
                } else {
                    palette.gold.opacity(0.8)
                },
            );
        }
    }
}

impl AppView {
    pub(super) fn study_plan_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        if !self.study_plan.loaded {
            self.reload_study_plans();
        }
        if self.study_plan.creating || self.study_plan.plans.is_empty() {
            return self.study_plan_create_view(window, cx);
        }

        let Some(plan) = self.active_study_plan().cloned() else {
            return self.study_plan_create_view(window, cx);
        };

        let plan_complete = plan.is_complete();
        let timed_v2 = plan.is_timed_v2();
        let active_chapter_idx = plan.active_chapter_index();
        let active_station_idx = plan.active_station_in_chapter(active_chapter_idx);
        let chapter_idx = self
            .study_plan
            .chapter_idx
            .min(plan.chapters.len().saturating_sub(1));
        let Some(chapter) = plan.chapters.get(chapter_idx) else {
            return self.study_plan_create_view(window, cx);
        };
        let selected_station_idx = self
            .study_plan
            .station_idx
            .min(chapter.stations.len().saturating_sub(1));
        let Some(station) = chapter.stations.get(selected_station_idx) else {
            return self.study_plan_create_view(window, cx);
        };

        let budget = if timed_v2 {
            plan.goal.daily_minutes.clamp(15, 360)
        } else {
            plan.visual.daily_budget.clamp(15, 120)
        };
        let base_budget = plan.goal.daily_minutes.max(15);
        let display_minutes = |item: &PlanItem| {
            if timed_v2 {
                item.est_minutes
            } else {
                item.scaled_minutes(base_budget, budget)
            }
        };
        let selected_is_active = !plan_complete
            && chapter_idx == active_chapter_idx
            && selected_station_idx == active_station_idx;
        let just_completed =
            self.study_plan.just_completed_station.as_deref() == Some(station.id.as_str());
        let editing = self.study_plan.edit_station;
        let can_change = !station.is_done() && (selected_is_active || just_completed || editing);
        let can_edit_completed = station.is_done() && (just_completed || editing);

        let plan_name = display_title(&plan.title);
        let ink = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let amber = design::star_accent(cx);
        let amber_ink: Hsla = rgb(0x2b2113).into();
        let atlas = AtlasPalette::new();

        let route_menu_options: Vec<(String, Action, bool, bool)> = self
            .study_plan
            .plans
            .iter()
            .map(|saved| {
                (
                    display_title(&saved.title),
                    Action::StudyPlan(Command::SelectPlan(saved.id.clone())),
                    saved.id == plan.id,
                    false,
                )
            })
            .collect();
        let route_button = if self.study_plan.plans.len() > 1 {
            self.button_menu(
                "plan-route-menu",
                ui.text("切换路线", "Cambiar ruta").to_string(),
                route_menu_options,
                cx,
            )
            .into_any_element()
        } else {
            div().into_any_element()
        };

        let mut more_options: Vec<(String, Action, bool, bool)> = vec![(
            ui.text("+ 新建路线", "+ Nueva ruta").to_string(),
            Action::StudyPlan(Command::ToggleCreate(true)),
            false,
            false,
        )];
        if !timed_v2 {
            more_options.extend([15u16, 30, 45, 60].into_iter().map(|mins| {
                (
                    match ui {
                        UiLang::Zh => format!("每日预算 {mins} 分钟"),
                        UiLang::Es => format!("Tiempo diario {mins} min"),
                    },
                    Action::StudyPlan(Command::SetBudget(mins)),
                    budget == mins,
                    false,
                )
            }));
        }
        more_options.push((
            ui.text("删除当前路线", "Eliminar ruta actual").to_string(),
            Action::StudyPlan(Command::DeleteActive),
            false,
            false,
        ));
        let more_button = self.button_menu(
            "plan-more-menu",
            ui.text("更多", "Más").to_string(),
            more_options,
            cx,
        );

        let top_bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .text_base()
                            .font_semibold()
                            .text_color(ink)
                            .min_w_0()
                            .truncate()
                            .child(plan_name),
                    )
                    .child(route_button),
            )
            .child(div().flex().items_center().gap_1().child(more_button));

        let route = build_route_map(&plan);
        let prefix_done = route.nodes.iter().take_while(|node| node.done).count();
        let overall_done = plan.done_stations();
        let overall_total = plan.total_stations();
        let current_day = plan
            .chapters
            .iter()
            .take(active_chapter_idx)
            .map(|chapter| chapter.stations.len())
            .sum::<usize>()
            + active_station_idx
            + 1;
        let current_number = if timed_v2 {
            current_day
        } else {
            active_station_idx + 1
        };
        let current_label = if plan_complete {
            ui.text("路线已完成", "Ruta completa").to_string()
        } else if timed_v2 {
            match ui {
                UiLang::Zh => format!("当前 · 第 {current_number} 天"),
                UiLang::Es => format!("Actual · día {current_number}"),
            }
        } else {
            match ui {
                UiLang::Zh => format!("当前 · 第 {current_number} 站"),
                UiLang::Es => format!("Actual · est. {current_number}"),
            }
        };
        let done_label = match (ui, timed_v2) {
            (UiLang::Zh, true) => format!("已完成 {overall_done}/{overall_total} 天"),
            (UiLang::Es, true) => format!("{overall_done}/{overall_total} días completados"),
            (UiLang::Zh, false) => format!("已完成 {overall_done}/{overall_total} 站"),
            (UiLang::Es, false) => format!("{overall_done}/{overall_total} estaciones completadas"),
        };
        let legend = if timed_v2 {
            ui.text("✧ 周复盘", "✧ Repaso semanal")
        } else {
            ui.text("✧ 章末复盘", "✧ Repaso final")
        };
        let progress = overall_done as f32 / overall_total.max(1) as f32;
        let map_header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .text_xs()
                    .font_semibold()
                    .text_color(atlas.ink)
                    .child(
                        div()
                            .text_size(px(17.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(atlas.jade)
                            .child(format!("{}%", overall_done * 100 / overall_total.max(1))),
                    )
                    .child(done_label),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .text_xs()
                    .child(div().text_color(atlas.muted).child(legend))
                    .child(
                        div()
                            .rounded_full()
                            .px_2()
                            .py_0p5()
                            .bg(if plan_complete {
                                atlas.jade
                            } else {
                                atlas.gold
                            }
                            .opacity(0.10))
                            .font_semibold()
                            .text_color(if plan_complete {
                                atlas.jade
                            } else {
                                atlas.gold
                            })
                            .child(current_label),
                    ),
            );

        let paint_nodes = route.nodes.clone();
        let paint_edges = route.edges;
        let paint_palette = atlas;
        let canvas_layer = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                paint_route_map(
                    window,
                    bounds,
                    &paint_nodes,
                    &paint_edges,
                    prefix_done,
                    &paint_palette,
                );
            },
        )
        .absolute()
        .inset_0();

        let mut node_elements: Vec<AnyElement> = Vec::new();
        for (node_index, node) in route.nodes.iter().enumerate() {
            let Some(node_chapter) = plan.chapters.get(node.chapter) else {
                continue;
            };
            let Some(node_station) = node_chapter.stations.get(node.station) else {
                continue;
            };
            let done = node.done;
            let node_number = if timed_v2 { node.day } else { node.station + 1 };
            let is_current = !plan_complete
                && node.chapter == active_chapter_idx
                && node.station == active_station_idx;
            let selected = node.chapter == chapter_idx && node.station == selected_station_idx;
            let preview = selected && !is_current;
            let is_terminal = node_index + 1 == route.nodes.len();
            let core = if is_current { 38.0 } else { 32.0 };
            let wrap = if is_current {
                62.0
            } else if preview {
                core + 16.0
            } else {
                core + 10.0
            };
            let tip = match (ui, timed_v2) {
                (UiLang::Zh, true) => format!(
                    "第 {} 天 · {} · {}/{} 项",
                    node_number,
                    truncate_chars(&node_station.title, 36),
                    node_station.done_count(),
                    node_station.items.len()
                ),
                (UiLang::Es, true) => format!(
                    "Día {} · {} · {}/{} pasos",
                    node_number,
                    truncate_chars(&node_station.title, 36),
                    node_station.done_count(),
                    node_station.items.len()
                ),
                (UiLang::Zh, false) => format!(
                    "第 {} 站 · {} · {}/{} 项",
                    node_number,
                    truncate_chars(&node_station.title, 36),
                    node_station.done_count(),
                    node_station.items.len()
                ),
                (UiLang::Es, false) => format!(
                    "Estación {} · {} · {}/{} pasos",
                    node_number,
                    truncate_chars(&node_station.title, 36),
                    node_station.done_count(),
                    node_station.items.len()
                ),
            };
            let (bg, fg, border, hover, active) = if done {
                (
                    rgb(0x10443f).into(),
                    atlas.jade,
                    atlas.jade,
                    rgb(0x196357).into(),
                    rgb(0x143934).into(),
                )
            } else if is_current {
                (
                    atlas.gold,
                    atlas.bg,
                    atlas.gold,
                    atlas.gold.opacity(0.92),
                    atlas.gold.opacity(0.84),
                )
            } else if node_station.is_capstone {
                (
                    atlas.future,
                    atlas.gold,
                    atlas.gold.opacity(0.78),
                    rgb(0x294961).into(),
                    rgb(0x203d57).into(),
                )
            } else {
                (
                    atlas.future,
                    atlas.ink,
                    atlas.border,
                    rgb(0x294961).into(),
                    rgb(0x203d57).into(),
                )
            };
            let glyph: AnyElement = if done {
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(fg)
                    .child("✓")
                    .into_any_element()
            } else if node_station.is_capstone {
                design::icon("discover", fg)
                    .size(px(15.))
                    .into_any_element()
            } else {
                div()
                    .text_size(px(if is_current { 16. } else { 12. }))
                    .font_semibold()
                    .text_color(fg)
                    .child(format!("{}", node_number))
                    .into_any_element()
            };
            let node_chapter_idx = node.chapter;
            let node_station_idx = node.station;
            let button = Button::new(ElementId::Name(SharedString::from(format!(
                "plan-day-{}-{}",
                node_chapter_idx, node_station_idx
            ))))
            .size(px(core))
            .p_0()
            .rounded_full()
            .border_1()
            .when(is_current || done, |button| button.border_2())
            .child(glyph)
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(bg)
                    .foreground(fg)
                    .border(border)
                    .hover(hover)
                    .active(active),
            )
            .tooltip(tip)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.handle(
                    Action::StudyPlan(Command::SelectDay(node_chapter_idx, node_station_idx)),
                    window,
                    cx,
                );
            }));

            let mut visual = div()
                .absolute()
                .left(px(-wrap / 2.))
                .top(px(-wrap / 2.))
                .w(px(wrap))
                .h(px(wrap))
                .flex()
                .items_center()
                .justify_center();
            if is_current {
                visual = visual
                    .child(
                        div()
                            .absolute()
                            .left(px((wrap - 60.0) / 2.))
                            .top(px((wrap - 60.0) / 2.))
                            .size(px(60.))
                            .rounded_full()
                            .border_1()
                            .bg(atlas.gold.opacity(0.07))
                            .shadow(vec![BoxShadow {
                                color: atlas.gold.opacity(0.24),
                                offset: point(px(0.), px(0.)),
                                blur_radius: px(22.),
                                spread_radius: px(-4.),
                            }])
                            .border_color(atlas.gold.opacity(0.22)),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px((wrap - 48.0) / 2.))
                            .top(px((wrap - 48.0) / 2.))
                            .size(px(48.))
                            .rounded_full()
                            .border_2()
                            .bg(atlas.bg)
                            .border_color(atlas.gold.opacity(0.76)),
                    );
                let beads = if timed_v2 {
                    node_station.items.len().clamp(1, 8)
                } else {
                    node_station.items.len().clamp(1, 6)
                };
                let bead_done = node_station.done_count();
                for bead in 0..beads {
                    let angle = -std::f32::consts::FRAC_PI_2
                        + bead as f32 * std::f32::consts::TAU / beads as f32;
                    let bead_x = 0.5 + angle.cos() * 0.40;
                    let bead_y = 0.5 + angle.sin() * 0.40;
                    visual = visual.child(
                        div()
                            .absolute()
                            .left(relative(bead_x))
                            .top(relative(bead_y))
                            .size(px(4.))
                            .ml(px(-2.))
                            .mt(px(-2.))
                            .rounded_full()
                            .bg(if bead < bead_done {
                                atlas.gold
                            } else {
                                atlas.future
                            })
                            .border_1()
                            .border_color(atlas.gold.opacity(if bead < bead_done {
                                0.95
                            } else {
                                0.45
                            })),
                    );
                }
            }
            if preview {
                visual = visual.child(
                    div()
                        .absolute()
                        .left(px((wrap - (core + 12.0)) / 2.))
                        .top(px((wrap - (core + 12.0)) / 2.))
                        .size(px(core + 12.0))
                        .rounded_full()
                        .border_2()
                        .border_color(atlas.ink.opacity(0.55)),
                );
            }
            visual = visual.child(button);
            node_elements.push(
                div()
                    .absolute()
                    .left(relative(node.x))
                    .top(relative(node.y))
                    .w(px(0.))
                    .h(px(0.))
                    .child(visual)
                    .into_any_element(),
            );
            if is_terminal {
                node_elements.push(
                    div()
                        .absolute()
                        .left(relative(node.x))
                        .top(relative(node.y))
                        .w(px(0.))
                        .h(px(0.))
                        .child(
                            div()
                                .absolute()
                                .left(px(-44.))
                                .top(px(if is_current { 32.0 } else { 26.0 }))
                                .w(px(88.))
                                .text_center()
                                .text_size(px(9.))
                                .text_color(atlas.muted)
                                .child(ui.text("终点", "Fin")),
                        )
                        .into_any_element(),
                );
            }
        }

        let mut map_inner = div()
            .relative()
            .w_full()
            .min_w(px(390.))
            .h(px(route.height))
            .child(canvas_layer);
        for row in &route.rows {
            let Some(row_chapter) = plan.chapters.get(row.chapter) else {
                continue;
            };
            let (heading, count) = row_progress_label(ui, row_chapter, timed_v2);
            let tone = if row_chapter.is_done() {
                atlas.jade
            } else if row.chapter == active_chapter_idx {
                atlas.gold
            } else {
                atlas.muted
            };
            map_inner = map_inner.child(
                div()
                    .absolute()
                    .left(px(0.))
                    .top(relative(row.label_y))
                    .w(relative(0.15))
                    .h(px(28.))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .border_l_2()
                    .border_color(tone.opacity(if row.chapter == active_chapter_idx {
                        1.
                    } else {
                        0.38
                    }))
                    .pl_2()
                    .text_size(px(11.))
                    .font_semibold()
                    .text_color(tone)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(div().child(heading))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(atlas.muted)
                            .child(count),
                    ),
            );
        }
        for element in node_elements {
            map_inner = map_inner.child(element);
        }

        let map_panel = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .px_4()
            .pt_3()
            .pb_1()
            .rounded_2xl()
            .border_1()
            .border_color(atlas.border)
            .bg(linear_gradient(
                145.,
                linear_color_stop(rgb(0x103843), 0.),
                linear_color_stop(atlas.bg, 0.86),
            ))
            .overflow_hidden()
            .child(map_header)
            .child(
                div()
                    .w_full()
                    .h(px(3.))
                    .rounded_full()
                    .bg(atlas.muted.opacity(0.18))
                    .child(
                        div()
                            .h_full()
                            .w(relative(progress))
                            .rounded_full()
                            .bg(atlas.jade),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .id("plan-constellation-scroll")
                    .overflow_x_scroll()
                    .child(map_inner),
            );

        let station_done = station.is_done();
        let status = station_status(ui, station, selected_is_active);
        let day_meta = match (ui, timed_v2) {
            (UiLang::Zh, true) => format!(
                "第 {} 天 / 共 {} 天 · 预计 {} 分钟 · {status}",
                station.station_index,
                plan.total_stations(),
                station.total_minutes()
            ),
            (UiLang::Es, true) => format!(
                "Día {} / {} · ~{} min · {status}",
                station.station_index,
                plan.total_stations(),
                station.total_minutes()
            ),
            (UiLang::Zh, false) => format!(
                "第 {} 站 / 共 {} 站 · {status}",
                station.station_index,
                chapter.stations.len()
            ),
            (UiLang::Es, false) => format!(
                "Estación {} / {} · {status}",
                station.station_index,
                chapter.stations.len()
            ),
        };
        let chapter_minutes: u16 = chapter
            .stations
            .iter()
            .flat_map(|station| station.items.iter())
            .map(display_minutes)
            .sum();
        let week_meta = if timed_v2 {
            match ui {
                UiLang::Zh => format!(
                    "第 {} 周 · 本周预计 {} 分钟",
                    chapter.index,
                    chapter.total_minutes()
                ),
                UiLang::Es => format!(
                    "Semana {} · ~{} min esta semana",
                    chapter.index,
                    chapter.total_minutes()
                ),
            }
        } else {
            match ui {
                UiLang::Zh => format!("第 {} 章 · 本章预计 {chapter_minutes} 分钟", chapter.index),
                UiLang::Es => format!("Capítulo {} · ~{chapter_minutes} min", chapter.index),
            }
        };
        let status_tone = if station_done {
            cx.theme().primary
        } else if selected_is_active {
            amber
        } else {
            cx.theme().border
        };
        let indicator = div()
            .size(px(28.))
            .flex_none()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .border_1()
            .border_color(status_tone)
            .bg(if station_done {
                cx.theme().primary
            } else if selected_is_active {
                amber
            } else {
                cx.theme().background
            })
            .text_size(px(11.))
            .font_semibold()
            .text_color(if station_done {
                cx.theme().primary_foreground
            } else if selected_is_active {
                amber_ink
            } else {
                muted
            })
            .child(if station_done {
                "✓".to_string()
            } else {
                format!("{}", station.station_index)
            });

        let detail_header = div()
            .flex()
            .items_start()
            .gap_2()
            .child(indicator)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .text_base()
                            .font_semibold()
                            .text_color(ink)
                            .child(station_title(ui, station, timed_v2)),
                    )
                    .child(div().text_xs().text_color(muted).child(day_meta)),
            )
            .when(station_done && !can_edit_completed, |view| {
                view.child(
                    self.button(
                        "plan-edit-station",
                        ui.text(
                            if timed_v2 {
                                "更正标记"
                            } else {
                                "更正本站标记"
                            },
                            if timed_v2 {
                                "Corregir marcas"
                            } else {
                                "Corregir esta estación"
                            },
                        ),
                        Action::StudyPlan(Command::EditStation(true)),
                        cx,
                    )
                    .xsmall()
                    .ghost(),
                )
            })
            .when(can_edit_completed && editing, |view| {
                view.child(
                    self.button(
                        "plan-finish-edit",
                        ui.text("完成更正", "Terminar corrección"),
                        Action::StudyPlan(Command::EditStation(false)),
                        cx,
                    )
                    .xsmall()
                    .ghost(),
                )
            });

        let mut week_header = div().flex().flex_wrap().items_center().gap_2().child(
            div()
                .text_xs()
                .font_semibold()
                .text_color(ink)
                .child(week_meta),
        );
        if chapter.is_done() {
            week_header = week_header.child(
                div()
                    .text_xs()
                    .font_semibold()
                    .text_color(cx.theme().primary)
                    .child(if timed_v2 {
                        ui.text("✓ 本周已完成", "✓ Semana completada")
                    } else {
                        ui.text("✓ 本章已完成", "✓ Capítulo completado")
                    }),
            );
        }
        let mut week_block = div().flex().flex_col().gap_0p5().child(week_header);
        if let Some(focus) = focus_text(chapter) {
            week_block =
                week_block.child(div().text_xs().text_color(muted).line_clamp(3).child(focus));
        }
        if chapter.is_done() {
            let stamps = chapter
                .stations
                .iter()
                .map(|station| station.stamp_label.trim())
                .filter(|label| !label.is_empty())
                .collect::<Vec<_>>();
            if !stamps.is_empty() {
                week_block = week_block.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_xs()
                        .text_color(cx.theme().primary)
                        .child(stamps.join(" · ")),
                );
            }
        }

        let next_target = plan.next_target_after(chapter_idx, selected_station_idx);
        let next_cta: Option<(String, Action)> =
            if !station_done && (can_change || can_edit_completed) {
                station.next_undone().and_then(|item| {
                    item.material_ref.as_ref().map(|mref| {
                        (
                            ui.text("打开下一项", "Abrir siguiente").to_string(),
                            Action::StudyPlan(Command::OpenRef(mref.clone())),
                        )
                    })
                })
            } else if station_done
                && (just_completed
                    || editing
                    || (chapter_idx == active_chapter_idx && chapter.is_done()))
            {
                Some(match next_target {
                    NextTarget::Station(next) => (
                        if timed_v2 {
                            ui.text("进入下一天", "Ir al día siguiente")
                        } else {
                            ui.text("进入下一站", "Ir a la estación siguiente")
                        }
                        .to_string(),
                        Action::StudyPlan(Command::SelectStation(next)),
                    ),
                    NextTarget::Chapter(next) => (
                        if timed_v2 {
                            ui.text("进入下一周", "Ir a la semana siguiente")
                        } else {
                            ui.text("进入下一章", "Ir al siguiente capítulo")
                        }
                        .to_string(),
                        Action::StudyPlan(Command::SelectChapter(next)),
                    ),
                    NextTarget::NewRoute => (
                        ui.text("开启新路线", "Nueva ruta").to_string(),
                        Action::StudyPlan(Command::ToggleCreate(true)),
                    ),
                })
            } else if plan_complete {
                let last_chapter = plan.chapters.len().saturating_sub(1);
                let last_station = plan
                    .chapters
                    .get(last_chapter)
                    .map(|chapter| chapter.stations.len().saturating_sub(1))
                    .unwrap_or(0);
                if chapter_idx == last_chapter && selected_station_idx == last_station {
                    Some((
                        ui.text("开启新路线", "Nueva ruta").to_string(),
                        Action::StudyPlan(Command::ToggleCreate(true)),
                    ))
                } else {
                    Some((
                        ui.text("查看路线终点", "Ver el final").to_string(),
                        Action::StudyPlan(Command::SelectDay(last_chapter, last_station)),
                    ))
                }
            } else if selected_is_active {
                None
            } else {
                Some((
                    if timed_v2 {
                        ui.text("回到当前天", "Volver al día actual")
                    } else {
                        ui.text("回到当前站", "Volver a la estación actual")
                    }
                    .to_string(),
                    Action::StudyPlan(Command::SelectDay(active_chapter_idx, active_station_idx)),
                ))
            };
        let cta = next_cta.map(|(label, action)| {
            self.button("plan-primary-cta", label, action, cx)
                .primary()
                .into_any_element()
        });
        let notice = (!self.study_plan.notice.is_empty()).then(|| {
            div()
                .text_xs()
                .text_color(muted)
                .child(self.study_plan.notice.clone())
                .into_any_element()
        });

        let remaining_next = station.next_undone().map(display_minutes);
        let remaining_total: u16 = station
            .items
            .iter()
            .filter(|item| !item.done)
            .map(display_minutes)
            .sum();
        let meta = div()
            .flex()
            .flex_col()
            .gap_1()
            .w_full()
            .min_w_0()
            .text_xs()
            .text_color(muted)
            .child(div().w_full().min_w_0().child(station.goal.clone()))
            .child({
                let done = station.done_count();
                let total = station.items.len();
                if remaining_next.is_some() {
                    format!(
                        "{} {done}/{total} {} · {} {remaining_total} {}",
                        ui.text("已完成", "Completado"),
                        ui.text("项", "pasos"),
                        ui.text("还需", "faltan"),
                        ui.text("分钟", "min")
                    )
                } else {
                    format!(
                        "{} {done}/{total} {}",
                        ui.text("已完成", "Completado"),
                        ui.text("项", "pasos")
                    )
                }
            });

        let mut tasks = div().flex().flex_col().gap_2();
        for (ii, item) in station.items.iter().enumerate() {
            let item_id = item.id.clone();
            let mins = display_minutes(item);
            let is_next_manual = !item.done
                && item.material_ref.is_none()
                && station.next_undone().is_some_and(|next| next.id == item.id);
            let primary_row = is_next_manual && selected_is_active;
            let mut row = div()
                .flex()
                .flex_col()
                .gap_2()
                .w_full()
                .px_3()
                .py_2()
                .rounded_lg()
                .border_1()
                .border_color(if item.done {
                    cx.theme().primary.opacity(0.35)
                } else if primary_row {
                    cx.theme().primary.opacity(0.30)
                } else {
                    cx.theme().border
                })
                .bg(if item.done {
                    cx.theme().secondary
                } else {
                    cx.theme().background
                })
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .text_color(if item.done { muted } else { ink })
                                .child(item.title.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(muted)
                                .child(format!("{mins} {}", ui.text("分钟", "min"))),
                        ),
                );
            let mut actions = div().flex().flex_wrap().items_center().gap_1();
            if can_change || can_edit_completed {
                let check = self
                    .button(
                        format!("plan-task-check-{ii}"),
                        if item.done {
                            ui.text("✓ 已完成", "✓ Hecha")
                        } else {
                            ui.text("标记完成", "Marcar hecha")
                        },
                        Action::StudyPlan(Command::ToggleItem(item_id)),
                        cx,
                    )
                    .xsmall()
                    .selected(item.done)
                    .when(primary_row, |button| button.primary());
                actions = actions.child(check);
            } else {
                actions = actions.child(
                    div()
                        .text_xs()
                        .text_color(if item.done { cx.theme().primary } else { muted })
                        .child(if item.done {
                            ui.text("✓ 已完成", "✓ Hecha")
                        } else {
                            ui.text("待完成", "Pendiente")
                        }),
                );
            }
            if let Some(mref) = &item.material_ref {
                let jump_label = match ui {
                    UiLang::Zh => format!("↗ {}", mref.short_label_zh()),
                    UiLang::Es => format!("↗ {}", mref.short_label_es()),
                };
                actions = actions.child(
                    self.button(
                        format!("plan-task-open-{ii}"),
                        jump_label,
                        Action::StudyPlan(Command::OpenRef(mref.clone())),
                        cx,
                    )
                    .xsmall()
                    .outline(),
                );
            }
            row = row.child(actions);
            tasks = tasks.child(row);
        }

        let mut detail = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .rounded_2xl()
            .border_1()
            .border_color(if selected_is_active && !plan_complete {
                amber.opacity(0.55)
            } else {
                cx.theme().border
            })
            .bg(cx.theme().background)
            .child(detail_header)
            .child(week_block)
            .when_some(cta, |view, cta| view.child(cta))
            .when_some(notice, |view, notice| view.child(notice))
            .child(meta)
            .child(tasks);
        let generic_timed_reason = timed_v2
            && matches!(
                station.reason.as_str(),
                "每日预算已拆成 10–45 分钟的任务块，并轮换使用本机真实材料。"
                    | "Presupuesto diario dividido en bloques de 10–45 min y materiales reales rotados de tu biblioteca."
            );
        if !station.reason.is_empty() && !generic_timed_reason {
            detail = detail.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(cx.theme().secondary)
                    .text_xs()
                    .text_color(muted)
                    .child(station.reason.clone()),
            );
        }
        if editing && !can_change {
            detail = detail.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().primary.opacity(0.35))
                    .text_xs()
                    .text_color(ink)
                    .child(ui.text(
                        "更正模式：这里的改动会立即保存，完成后可回到当前学习位置。",
                        "Modo corrección: los cambios se guardan al instante. Puedes volver a tu día actual al terminar.",
                    )),
            );
        }

        let available = (f32::from(window.viewport_size().width)
            - 224. * self.navigation_progress()
            - if self.assistant_embedded {
                self.assistant_width
            } else {
                0.
            }
            - 64.)
            .max(0.);
        let detail_width = (available * 0.36).clamp(350., 390.);
        let two_column = available >= 880.;
        let body = if two_column {
            div()
                .flex()
                .items_start()
                .gap_4()
                .child(div().flex_1().min_w_0().child(map_panel))
                .child(div().w(px(detail_width)).flex_none().child(detail))
        } else {
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(map_panel)
                .child(detail)
        };

        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded_2xl()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(top_bar)
            .child(body)
            .into_any_element()
    }

    fn study_plan_create_view(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let draft = &self.study_plan.draft;
        let running = self.tasks.foreground.is_running();
        let has_existing = !self.study_plan.plans.is_empty();
        let hours_raw = self.value(InputKey::PlanHours, cx);
        let days_raw = self.value(InputKey::PlanDays, cx);
        let input_error = if !hours_raw.trim().is_empty() {
            parse_daily_hours(&hours_raw).err().map(|_| match ui {
                UiLang::Zh => "每日学习时间请输入 0.25–6 之间的小时数（如 1.5，或逗号 1,5），范围 15–360 分钟。".to_string(),
                UiLang::Es => "Introduce entre 0,25 y 6 horas diarias (p. ej., 1,5); rango de 15 a 360 minutos.".to_string(),
            })
        } else if !days_raw.trim().is_empty() {
            match days_raw.trim().parse::<u16>() {
                Ok(days) if (5..=30).contains(&days) => None,
                _ => Some(match ui {
                    UiLang::Zh => "计划天数需为 5–30 的整数。".to_string(),
                    UiLang::Es => "Los días deben ser un entero entre 5 y 30.".to_string(),
                }),
            }
        } else {
            None
        };

        let templates = [
            ui.text("托福听说冲刺", "Sprint TOEFL escucha y habla"),
            ui.text("雅思精听备考", "Preparación IELTS escucha"),
            ui.text("日常听说精进", "Escucha y habla diaria"),
            ui.text("西语沉浸路线", "Inmersión en español"),
        ];
        let sources: [(u8, &str, bool); 6] = [
            (0, ui.text("视频收藏", "Vídeos"), draft.include_video),
            (1, ui.text("音频练习", "Audios"), draft.include_audio),
            (2, ui.text("闪卡复习", "Tarjetas"), draft.include_flashcards),
            (3, ui.text("口语题库", "Habla"), draft.include_speaking),
            (4, ui.text("写作题库", "Escritura"), draft.include_writing),
            (5, ui.text("文档阅读", "Documentos"), draft.include_docs),
        ];

        panel(cx)
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_lg().font_semibold().child(ui.text(
                                "创建学习路线",
                                "Crear una ruta de estudio",
                            )))
                            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(
                                ui.text(
                                    "按每周 7 天排布每日路线：输入每日小时数，周内最后一天固定复盘。保留目标、天数与本机资料选择，支持离线秒开或 AI 智能规划。",
                                    "Organiza una ruta diaria por semanas de 7 días: indica las horas diarias y el último día de cada semana es repaso. Conserva meta, duración y materiales locales; offline o con IA.",
                                ),
                            )),
                    )
                    .when(has_existing, |v| {
                        v.child(
                            self.button(
                                "plan-create-cancel",
                                ui.text("返回路线图", "Volver al mapa"),
                                Action::StudyPlan(Command::ToggleCreate(false)),
                                cx,
                            )
                            .ghost(),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text("1. 选择目标模板", "1. Plantilla de meta")),
                    )
                    .child(div().flex().flex_wrap().gap_2().children(
                        templates.into_iter().enumerate().map(|(i, tpl)| {
                            self.button(
                                format!("plan-tpl-{i}"),
                                tpl,
                                Action::StudyPlan(Command::SelectTemplate(tpl.into())),
                                cx,
                            )
                            .small()
                            .selected(draft.template == tpl)
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text("2. 补充你的目标与天数", "2. Meta y duración")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(div().flex_1().min_w(px(220.)).child(Input::new(&self.inputs[InputKey::PlanGoal])))
                            .child(div().w(px(110.)).child(Input::new(&self.inputs[InputKey::PlanDays]))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(ui.text(
                                        "3. 每日学习小时数：",
                                        "3. Horas de estudio diarias:",
                                    )),
                            )
                            .child(
                                div()
                                    .w(px(190.))
                                    .child(Input::new(&self.inputs[InputKey::PlanHours])),
                            )
                            .children([30u16, 60, 90, 180].into_iter().map(|mins| {
                                let label = match ui {
                                    UiLang::Zh => {
                                        format!("{} 小时", format_daily_hours(mins, false))
                                    }
                                    UiLang::Es => {
                                        format!("{} h", format_daily_hours(mins, true))
                                    }
                                };
                                self.button(
                                    format!("plan-draft-min-{mins}"),
                                    label,
                                    Action::StudyPlan(Command::SetDraftMinutes(mins)),
                                    cx,
                                )
                                .small()
                                .selected(draft.daily_minutes == mins)
                            })),
                    )
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(
                        ui.text(
                            "范围 0.25–6 小时（15–360 分钟），支持小数逗号；默认 30 分钟。",
                            "Rango 0,25–6 h (15–360 min), admite coma decimal; por defecto 30 min.",
                        ),
                    ))
                    .when_some(input_error, |v, error| {
                        v.child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .border_1()
                                .border_color(cx.theme().danger)
                                .text_xs()
                                .text_color(cx.theme().danger)
                                .child(error),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text("4. 纳入本机资料：", "4. Materiales:")),
                    )
                    .children(sources.into_iter().map(|(bit, label, on)| {
                        self.button(
                            format!("plan-src-{bit}"),
                            if on {
                                format!("✓ {label}")
                            } else {
                                label.to_string()
                            },
                            Action::StudyPlan(Command::ToggleSource(bit)),
                            cx,
                        )
                        .small()
                        .selected(on)
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_3()
                    .pt_2()
                    .child(
                        self.button(
                            "plan-gen-offline",
                            ui.text("离线生成学习路线", "Crear ruta offline"),
                            Action::StudyPlan(Command::GenerateOffline),
                            cx,
                        )
                        .primary()
                        .disabled(running),
                    )
                    .child(
                        self.button(
                            "plan-gen-ai",
                            ui.text("✨ 用 AI 规划路线", "✨ Planificar con IA"),
                            Action::StudyPlan(Command::GenerateAi),
                            cx,
                        )
                        .outline()
                        .disabled(running),
                    ),
            )
            .when(!self.study_plan.notice.is_empty(), |v| {
                v.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(self.study_plan.notice.clone()),
                )
            })
            .into_any_element()
    }

    pub(super) fn active_study_plan(&self) -> Option<&StudyPlan> {
        let id = self.study_plan.selected_id.as_deref();
        id.and_then(|id| self.study_plan.plans.iter().find(|p| p.id == id))
            .or_else(|| self.study_plan.plans.first())
    }

    pub(super) fn reload_study_plans(&mut self) {
        self.study_plan.loaded = true;
        if let Ok(plans) = clarora_gpui::study_plan::store::list_plans(&self.lib) {
            self.study_plan.plans = plans;
            if self.study_plan.selected_id.is_none()
                || !self
                    .study_plan
                    .plans
                    .iter()
                    .any(|p| Some(p.id.as_str()) == self.study_plan.selected_id.as_deref())
            {
                self.study_plan.selected_id = self.study_plan.plans.first().map(|p| p.id.clone());
            }
            if let Some(plan) = self.active_study_plan() {
                let ch = plan.active_chapter_index();
                let st = plan.active_station_in_chapter(ch);
                self.study_plan.chapter_idx = ch;
                self.study_plan.station_idx = st;
                self.study_plan.just_completed_station = None;
                self.study_plan.edit_station = false;
            }
        }
    }

    pub(super) fn draft_goal(&self, cx: &Context<Self>) -> std::result::Result<PlanGoal, String> {
        let mut goal = self.study_plan.draft.clone();
        let desc = self.value(InputKey::PlanGoal, cx).trim().to_string();
        if !desc.is_empty() {
            goal.description = desc;
        }
        let days_raw = self.value(InputKey::PlanDays, cx);
        if days_raw.trim().is_empty() {
            goal.days = goal.days.clamp(5, 30);
        } else {
            let days = days_raw.trim().parse::<u16>().map_err(|_| {
                self.ui_lang
                    .text(
                        "计划天数需为 5–30 的整数。",
                        "Los días deben ser un entero entre 5 y 30.",
                    )
                    .to_string()
            })?;
            if !(5..=30).contains(&days) {
                return Err(self
                    .ui_lang
                    .text(
                        "计划天数需为 5–30 的整数。",
                        "Los días deben ser un entero entre 5 y 30.",
                    )
                    .to_string());
            }
            goal.days = days;
        }
        let hours_raw = self.value(InputKey::PlanHours, cx);
        if hours_raw.trim().is_empty() {
            goal.daily_minutes = goal.daily_minutes.clamp(15, 360);
        } else {
            goal.daily_minutes = parse_daily_hours(&hours_raw).map_err(|_| {
                self.ui_lang
                    .text(
                        "每日学习时间请输入 0.25–6 之间的小时数（如 1.5，或逗号 1,5），范围 15–360 分钟。",
                        "Introduce entre 0,25 y 6 horas diarias (p. ej., 1,5); rango de 15 a 360 minutos.",
                    )
                    .to_string()
            })?;
        }
        Ok(goal)
    }
}
