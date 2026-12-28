//! Daily study roadmap view (`"plan"` page).
use super::*;
use crate::gpui_component::StyledExt;
use clarora_gpui::study_plan::{
    MaterialRef, PlanChapter, PlanGoal, PlanItem, PlanStation, StudyPlan, display_title,
    format_daily_hours, parse_daily_hours,
};

#[derive(Clone, Debug)]
pub(crate) enum Command {
    SelectPlan(String),
    #[cfg(feature = "probes")]
    SelectStation(usize),
    SelectDay(usize, usize),
    ToggleItem(String),
    EditStation(bool),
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
    slot: u16,
    capstone: bool,
    done: bool,
    ready: bool,
    x: f32,
    y: f32,
}

#[derive(Clone)]
struct RouteRow {
    label: String,
    count: String,
    done: bool,
    active: bool,
    label_y: f32,
    divider_y: Option<f32>,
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

fn skill_icon_name(skill: &str, capstone: bool) -> &'static str {
    if capstone {
        return "discover";
    }
    match skill {
        "listening" | "audio" => "listening",
        "video" => "video",
        "flashcard" | "flashcards" => "flashcard",
        "speaking" => "speaking",
        "writing" => "writing",
        "reading" => "pdf",
        _ => "discover",
    }
}

fn skill_short_label(ui: UiLang, skill: &str, capstone: bool) -> &'static str {
    if capstone {
        return ui.text("周复盘", "Repaso");
    }
    match skill {
        "listening" | "audio" => ui.text("听力", "Escucha"),
        "video" => ui.text("视频", "Vídeo"),
        "flashcard" | "flashcards" => ui.text("闪卡", "Tarjetas"),
        "speaking" => ui.text("口语", "Habla"),
        "writing" => ui.text("写作", "Escritura"),
        "reading" => ui.text("阅读", "Lectura"),
        "review" => ui.text("复盘", "Repaso"),
        _ => ui.text("练习", "Práctica"),
    }
}

fn build_dag_route_map(plan: &StudyPlan, ui: UiLang) -> RouteMap {
    struct DayGroup<'a> {
        chapter: usize,
        day: u16,
        stations: Vec<(usize, &'a PlanStation)>,
    }
    struct DayLayout<'a> {
        chapter: usize,
        day: u16,
        positioned: Vec<(usize, &'a PlanStation, usize)>,
        cols: usize,
        max_stack: usize,
    }

    // Group stations by (chapter_idx, effective_day) so every day is its own
    // horizontal swimlane row, and completed days always stay expanded.
    let mut day_groups: Vec<DayGroup<'_>> = Vec::new();
    for (ch_idx, chapter) in plan.chapters.iter().enumerate() {
        for (st_idx, station) in chapter.stations.iter().enumerate() {
            let day = station.effective_day();
            if let Some(last) = day_groups.last_mut()
                && last.chapter == ch_idx
                && last.day == day
            {
                last.stations.push((st_idx, station));
            } else {
                day_groups.push(DayGroup {
                    chapter: ch_idx,
                    day,
                    stations: vec![(st_idx, station)],
                });
            }
        }
    }

    // Compute intra-day topological column for each node from its same-day `depends_on`.
    let mut day_layouts: Vec<DayLayout<'_>> = Vec::with_capacity(day_groups.len());
    let mut global_max_cols = 1usize;
    for group in day_groups {
        let mut col_by_id: std::collections::BTreeMap<&str, usize> =
            std::collections::BTreeMap::new();
        let mut positioned = Vec::with_capacity(group.stations.len());
        let mut col_counts: std::collections::BTreeMap<usize, usize> =
            std::collections::BTreeMap::new();
        let mut max_col = 0usize;
        for (st_idx, station) in group.stations {
            let col = station
                .depends_on
                .iter()
                .filter_map(|dep| col_by_id.get(dep.as_str()).copied())
                .max()
                .map(|c| c + 1)
                .unwrap_or(0);
            col_by_id.insert(station.id.as_str(), col);
            *col_counts.entry(col).or_insert(0) += 1;
            max_col = max_col.max(col);
            positioned.push((st_idx, station, col));
        }
        let cols = max_col + 1;
        let max_stack = col_counts.values().copied().max().unwrap_or(1);
        global_max_cols = global_max_cols.max(cols);
        day_layouts.push(DayLayout {
            chapter: group.chapter,
            day: group.day,
            positioned,
            cols,
            max_stack,
        });
    }

    let top = 48.0_f32;
    let bottom = 48.0_f32;
    let mut row_centers: Vec<(f32, f32)> = Vec::with_capacity(day_layouts.len());
    let mut cursor_y = top;
    for layout in &day_layouts {
        let lane_height = if layout.max_stack >= 2 {
            148.0_f32
        } else {
            92.0_f32
        };
        let center_y = cursor_y + lane_height * 0.5 - 24.0;
        let divider_y = cursor_y + lane_height - 24.0;
        row_centers.push((center_y, divider_y));
        cursor_y += lane_height;
    }
    let height = (cursor_y - 24.0 + bottom).max(160.0);

    let x_lo = 0.24_f32;
    let x_hi = 0.88_f32;
    let col_step = if global_max_cols > 1 {
        (x_hi - x_lo) / (global_max_cols - 1) as f32
    } else {
        0.0
    };

    let mut rows = Vec::with_capacity(day_layouts.len());
    let mut nodes = Vec::new();
    let total_rows = day_layouts.len();
    for (row_idx, layout) in day_layouts.into_iter().enumerate() {
        let DayLayout {
            chapter: ch_idx,
            day,
            positioned,
            cols,
            ..
        } = layout;
        let dir = if row_idx % 2 == 0 { 1.0_f32 } else { -1.0_f32 };
        let start_x = if dir > 0.0 { x_lo } else { x_hi };
        let (center_y, divider_y) = row_centers[row_idx];
        let done_in_day = positioned.iter().filter(|(_, s, _)| s.is_done()).count();
        let total_in_day = positioned.len();
        let day_done = total_in_day > 0 && done_in_day == total_in_day;
        let day_active = positioned.iter().any(|(_, s, _)| plan.is_station_ready(s));
        let week_no = plan
            .chapters
            .get(ch_idx)
            .map(|c| c.index)
            .unwrap_or(ch_idx as u16 + 1);
        let stamp = if day_done { " ✓" } else { "" };
        let label = match ui {
            UiLang::Zh => format!("第 {day} 天 · W{week_no}"),
            UiLang::Es => format!("Día {day} · S{week_no}"),
        };
        rows.push(RouteRow {
            label,
            count: format!("{done_in_day}/{total_in_day}{stamp}"),
            done: day_done,
            active: day_active,
            label_y: (center_y - 16.0).max(2.0) / height,
            divider_y: (row_idx + 1 < total_rows).then_some(divider_y / height),
        });

        let mut per_col: Vec<Vec<(usize, &PlanStation)>> = vec![Vec::new(); cols];
        for (st_idx, station, col) in positioned {
            per_col[col].push((st_idx, station));
        }
        let end_x = if dir > 0.0 { x_hi } else { x_lo };
        let span = (end_x - start_x).abs();
        let has_parallel_entry = per_col.first().is_some_and(|b| b.len() >= 2);
        // Keep exact chapter.stations order when pushing into `nodes` so flat
        // indices match `plan.dag_edges()`.
        let mut coords: std::collections::BTreeMap<usize, (f32, f32)> =
            std::collections::BTreeMap::new();
        for (col, bucket) in per_col.iter().enumerate() {
            let x = if cols == 1 {
                if has_parallel_entry {
                    start_x + dir * (span * 0.5)
                } else {
                    0.46
                }
            } else if has_parallel_entry {
                // Reserve `start_x` as the diamond fork vertex `V` so the
                // incoming vertical line from the previous day splits
                // symmetrically into the parallel entry nodes, forming a ◇.
                let half_diamond = if cols == 2 {
                    span * 0.5
                } else {
                    (span / (cols as f32 + 0.55)).min(0.18)
                };
                match col {
                    0 => start_x + dir * half_diamond,
                    1 => start_x + dir * (half_diamond * 2.0),
                    _ => {
                        let rem_start = start_x + dir * (half_diamond * 2.0);
                        let rem_cols = (cols - 2).max(1) as f32;
                        let frac = (col - 1) as f32 / rem_cols;
                        rem_start + (end_x - rem_start) * frac
                    }
                }
            } else {
                start_x + dir * col as f32 * col_step
            };
            let count = bucket.len();
            for (slot_in_col, (st_idx, _)) in bucket.iter().enumerate() {
                let y_offset = if count <= 1 {
                    0.0
                } else {
                    (slot_in_col as f32 - (count as f32 - 1.0) / 2.0) * 68.0
                };
                coords.insert(*st_idx, (x, (center_y + y_offset) / height));
            }
        }
        let mut ordered: Vec<(usize, &PlanStation)> = per_col.into_iter().flatten().collect();
        ordered.sort_by_key(|(st_idx, _)| *st_idx);
        for (st_idx, station) in ordered {
            let (x, y) = coords[&st_idx];
            nodes.push(RouteNode {
                chapter: ch_idx,
                station: st_idx,
                day: usize::from(day),
                slot: station.slot_index,
                capstone: station.is_capstone,
                done: station.is_done(),
                ready: plan.is_station_ready(station),
                x,
                y,
            });
        }
    }

    let edges = plan.dag_edges();
    RouteMap {
        rows,
        nodes,
        edges,
        height,
    }
}

fn focus_text(chapter: &PlanChapter) -> Option<String> {
    let focus = chapter.focus.trim();
    if focus.is_empty() {
        return None;
    }
    let n = chapter.day_count();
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

fn paint_straight_segment(
    window: &mut Window,
    p0: Point<Pixels>,
    p1: Point<Pixels>,
    color: Hsla,
    width: Pixels,
    glow: Option<Hsla>,
) {
    if let Some(glow_color) = glow {
        let mut g = PathBuilder::stroke(px(6.5));
        g.move_to(p0);
        g.line_to(p1);
        if let Ok(path) = g.build() {
            window.paint_path(path, glow_color);
        }
    }
    let mut builder = PathBuilder::stroke(width);
    builder.move_to(p0);
    builder.line_to(p1);
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn paint_arrowhead(
    window: &mut Window,
    p0: Point<Pixels>,
    p1: Point<Pixels>,
    color: Hsla,
    pullback: f32,
) {
    let dx = f32::from(p1.x - p0.x);
    let dy = f32::from(p1.y - p0.y);
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < pullback + 4.0 {
        return;
    }
    let ux = dx / dist;
    let uy = dy / dist;
    let tip = point(p1.x - px(ux * pullback), p1.y - px(uy * pullback));
    let back = 6.0_f32;
    let wing = 3.8_f32;
    let left = point(
        tip.x - px(ux * back - uy * wing),
        tip.y - px(uy * back + ux * wing),
    );
    let right = point(
        tip.x - px(ux * back + uy * wing),
        tip.y - px(uy * back - ux * wing),
    );
    let mut arrow = PathBuilder::stroke(px(1.6));
    arrow.move_to(left);
    arrow.line_to(tip);
    arrow.line_to(right);
    if let Ok(path) = arrow.build() {
        window.paint_path(path, color);
    }
}

fn paint_dag_edges(
    window: &mut Window,
    bounds: &Bounds<Pixels>,
    nodes: &[RouteNode],
    edges: &[(usize, usize)],
    palette: &AtlasPalette,
) {
    // Group cross-day edges by `(from_idx, target_day)` so 1-to-many parallel
    // day entries render as a clean vertical trunk into a diamond fork vertex V,
    // then branch symmetrically to each parallel node (forming a ◇).
    let mut cross_day_groups: std::collections::BTreeMap<(usize, usize), Vec<usize>> =
        std::collections::BTreeMap::new();

    for &(from, to) in edges {
        let (Some(a), Some(b)) = (nodes.get(from), nodes.get(to)) else {
            continue;
        };
        if a.day != b.day {
            cross_day_groups.entry((from, b.day)).or_default().push(to);
            continue;
        }
        let p0 = route_point(bounds, a.x, a.y);
        let p1 = route_point(bounds, b.x, b.y);
        let color = if a.done && b.done {
            palette.jade
        } else if a.done {
            palette.gold.opacity(0.78)
        } else {
            palette.border.opacity(0.78)
        };
        let width = if a.done && b.done {
            px(2.4)
        } else if a.done {
            px(1.8)
        } else {
            px(1.4)
        };
        let glow = (a.done && b.done).then(|| palette.jade.opacity(0.12));
        paint_straight_segment(window, p0, p1, color, width, glow);
        paint_arrowhead(window, p0, p1, color, 22.0);
    }

    for ((from, _target_day), targets) in cross_day_groups {
        let Some(a) = nodes.get(from) else {
            continue;
        };
        let p0 = route_point(bounds, a.x, a.y);
        if targets.len() >= 2 {
            // Compute the diamond entry vertex `V` directly below `p0` at the
            // vertical center of the parallel entry nodes.
            let mut sum_y = 0.0_f32;
            let mut count = 0usize;
            let mut all_targets_done = true;
            for &to in &targets {
                if let Some(b) = nodes.get(to) {
                    sum_y += b.y;
                    count += 1;
                    all_targets_done &= b.done;
                }
            }
            if count == 0 {
                continue;
            }
            let vertex = route_point(bounds, a.x, sum_y / count as f32);
            let trunk_done = a.done && all_targets_done;
            let trunk_color = if trunk_done {
                palette.jade
            } else if a.done {
                palette.gold.opacity(0.78)
            } else {
                palette.border.opacity(0.78)
            };
            let trunk_width = if trunk_done {
                px(2.4)
            } else if a.done {
                px(1.8)
            } else {
                px(1.4)
            };
            let trunk_glow = trunk_done.then(|| palette.jade.opacity(0.12));
            // 1) Vertical trunk from previous day's sink straight into diamond vertex V.
            paint_straight_segment(window, p0, vertex, trunk_color, trunk_width, trunk_glow);
            // Downward chevron at the midpoint of the vertical trunk.
            let mid = point((p0.x + vertex.x) * 0.5, (p0.y + vertex.y) * 0.5);
            let mut chev = PathBuilder::stroke(px(1.8));
            chev.move_to(mid + point(px(-4.), px(-3.)));
            chev.line_to(mid + point(px(0.), px(1.5)));
            chev.line_to(mid + point(px(4.), px(-3.)));
            if let Ok(path) = chev.build() {
                window.paint_path(path, trunk_color);
            }
            // Crisp small diamond vertex dot at V.
            let r = px(3.5);
            let mut vdot = PathBuilder::fill();
            vdot.move_to(vertex - point(px(0.), r));
            vdot.line_to(vertex + point(r, px(0.)));
            vdot.line_to(vertex + point(px(0.), r));
            vdot.line_to(vertex - point(r, px(0.)));
            vdot.close();
            if let Ok(path) = vdot.build() {
                window.paint_path(path, trunk_color);
            }
            // 2) Symmetrical diagonal branches from diamond vertex V to each parallel node.
            for &to in &targets {
                let Some(b) = nodes.get(to) else {
                    continue;
                };
                let p1 = route_point(bounds, b.x, b.y);
                let branch_done = a.done && b.done;
                let color = if branch_done {
                    palette.jade
                } else if a.done {
                    palette.gold.opacity(0.78)
                } else {
                    palette.border.opacity(0.78)
                };
                let width = if branch_done {
                    px(2.4)
                } else if a.done {
                    px(1.8)
                } else {
                    px(1.4)
                };
                let glow = branch_done.then(|| palette.jade.opacity(0.12));
                paint_straight_segment(window, vertex, p1, color, width, glow);
                paint_arrowhead(window, vertex, p1, color, 22.0);
            }
        } else if let Some(&to) = targets.first()
            && let Some(b) = nodes.get(to)
        {
            let p1 = route_point(bounds, b.x, b.y);
            let edge_done = a.done && b.done;
            let color = if edge_done {
                palette.jade
            } else if a.done {
                palette.gold.opacity(0.78)
            } else {
                palette.border.opacity(0.78)
            };
            let width = if edge_done {
                px(2.4)
            } else if a.done {
                px(1.8)
            } else {
                px(1.4)
            };
            let glow = edge_done.then(|| palette.jade.opacity(0.12));
            paint_straight_segment(window, p0, p1, color, width, glow);
            let mid = point((p0.x + p1.x) * 0.5, (p0.y + p1.y) * 0.5);
            let mut chev = PathBuilder::stroke(px(1.8));
            chev.move_to(mid + point(px(-4.), px(-3.)));
            chev.line_to(mid + point(px(0.), px(1.5)));
            chev.line_to(mid + point(px(4.), px(-3.)));
            if let Ok(path) = chev.build() {
                window.paint_path(path, color);
            }
        }
    }
}

struct RoutePaintData {
    nodes: Vec<RouteNode>,
    edges: Vec<(usize, usize)>,
    dividers: Vec<f32>,
    palette: AtlasPalette,
}

fn paint_route_map(window: &mut Window, bounds: Bounds<Pixels>, data: &RoutePaintData) {
    let nodes = &data.nodes;
    let edges = &data.edges;
    let dividers = &data.dividers;
    let palette = &data.palette;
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

    for &div_y in dividers {
        let y = bounds.top() + bounds.size.height * div_y;
        window.paint_quad(fill(
            Bounds::new(
                point(bounds.left() + px(4.), y),
                size(bounds.size.width - px(8.), px(1.)),
            ),
            palette.border.opacity(0.22),
        ));
    }
    paint_dag_edges(window, &bounds, nodes, edges, palette);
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

        let display_minutes = |item: &PlanItem| item.est_minutes;
        let selected_is_active = !plan_complete && plan.is_station_ready(station);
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

        let more_options: Vec<(String, Action, bool, bool)> = vec![
            (
                ui.text("+ 新建路线", "+ Nueva ruta").to_string(),
                Action::StudyPlan(Command::ToggleCreate(true)),
                false,
                false,
            ),
            (
                ui.text("删除当前路线", "Eliminar ruta actual").to_string(),
                Action::StudyPlan(Command::DeleteActive),
                false,
                false,
            ),
        ];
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

        let route = build_dag_route_map(&plan, ui);
        let overall_done = plan.done_stations();
        let overall_total = plan.total_stations();
        let total_days = plan.total_days();
        let done_days = plan.done_days();
        let current_day = plan
            .chapters
            .get(active_chapter_idx)
            .and_then(|c| c.stations.get(active_station_idx))
            .map(|s| usize::from(s.effective_day()))
            .unwrap_or(1);
        let current_label = if plan_complete {
            ui.text("路线已完成", "Ruta completa").to_string()
        } else {
            match ui {
                UiLang::Zh => format!("当前 · 第 {current_day} 天"),
                UiLang::Es => format!("Actual · día {current_day}"),
            }
        };
        let done_label = match ui {
            UiLang::Zh => {
                format!("已完成 {overall_done}/{overall_total} 节点 · {done_days}/{total_days} 天")
            }
            UiLang::Es => {
                format!("{overall_done}/{overall_total} nodos · {done_days}/{total_days} días")
            }
        };
        let legend = ui.text("✧ 周复盘", "✧ Repaso semanal");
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

        let paint_data = RoutePaintData {
            nodes: route.nodes.clone(),
            edges: route.edges,
            dividers: route.rows.iter().filter_map(|r| r.divider_y).collect(),
            palette: atlas,
        };
        let canvas_layer = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                paint_route_map(window, bounds, &paint_data);
            },
        )
        .absolute()
        .inset_0();

        let mut node_elements: Vec<AnyElement> = Vec::new();
        for node in &route.nodes {
            let Some(node_chapter) = plan.chapters.get(node.chapter) else {
                continue;
            };
            let Some(node_station) = node_chapter.stations.get(node.station) else {
                continue;
            };
            let done = node.done;
            let is_current = !plan_complete && node.ready;
            let selected = node.chapter == chapter_idx && node.station == selected_station_idx;
            let core = if is_current { 34.0 } else { 30.0 };
            let wrap = if is_current {
                52.0
            } else if selected {
                core + 16.0
            } else {
                core + 10.0
            };
            let tip = match ui {
                UiLang::Zh => format!(
                    "第 {} 天 · 节点 {} · {} · {} 分钟",
                    node.day,
                    node.slot,
                    truncate_chars(&node_station.title, 36),
                    node_station.total_minutes()
                ),
                UiLang::Es => format!(
                    "Día {} · nodo {} · {} · {} min",
                    node.day,
                    node.slot,
                    truncate_chars(&node_station.title, 36),
                    node_station.total_minutes()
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
            } else {
                design::icon(
                    skill_icon_name(node_station.primary_skill(), node_station.is_capstone),
                    fg,
                )
                .size(px(15.))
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
            .border_color(border)
            .child(glyph)
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(bg)
                    .foreground(fg)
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
                visual = visual.child(
                    div()
                        .absolute()
                        .left(px((wrap - 46.0) / 2.))
                        .top(px((wrap - 46.0) / 2.))
                        .size(px(46.))
                        .rounded_full()
                        .border_2()
                        .bg(atlas.bg)
                        .border_color(atlas.gold.opacity(0.76)),
                );
            }
            if selected {
                visual = visual.child(
                    div()
                        .absolute()
                        .left(px((wrap - (core + 12.0)) / 2.))
                        .top(px((wrap - (core + 12.0)) / 2.))
                        .size(px(core + 12.0))
                        .rounded_full()
                        .border_2()
                        .border_color(atlas.ink.opacity(0.65)),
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
            let caption = format!(
                "{} {}m",
                skill_short_label(ui, node_station.primary_skill(), node_station.is_capstone),
                node_station.total_minutes()
            );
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
                            .left(px(-48.))
                            .top(px(core * 0.5 + 4.0))
                            .w(px(96.))
                            .text_center()
                            .text_size(px(10.))
                            .text_color(if done {
                                atlas.jade
                            } else if is_current {
                                atlas.gold
                            } else {
                                atlas.muted
                            })
                            .truncate()
                            .child(caption),
                    )
                    .into_any_element(),
            );
        }

        let mut map_inner = div()
            .relative()
            .w_full()
            .min_w(px(390.))
            .h(px(route.height))
            .child(canvas_layer);
        for row in &route.rows {
            let tone = if row.done {
                atlas.jade
            } else if row.active {
                atlas.gold
            } else {
                atlas.muted
            };
            map_inner = map_inner.child(
                div()
                    .absolute()
                    .left(px(0.))
                    .top(relative(row.label_y))
                    .w(relative(0.17))
                    .h(px(30.))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .border_l_2()
                    .border_color(tone.opacity(if row.active { 1. } else { 0.38 }))
                    .pl_2()
                    .text_size(px(11.))
                    .font_semibold()
                    .text_color(tone)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(div().child(row.label.clone()))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(atlas.muted)
                            .child(row.count.clone()),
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
        let day_no = station.effective_day();
        let day_total = chapter
            .stations
            .iter()
            .filter(|s| s.effective_day() == day_no)
            .count();
        let day_meta = match ui {
            UiLang::Zh => format!(
                "第 {day_no} 天 · 节点 {}/{day_total} · 预计 {} 分钟 · {status}",
                station.slot_index,
                station.total_minutes()
            ),
            UiLang::Es => format!(
                "Día {day_no} · nodo {}/{day_total} · ~{} min · {status}",
                station.slot_index,
                station.total_minutes()
            ),
        };
        let week_meta = match ui {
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

        let prereq_note = if !station.depends_on.is_empty() {
            let mut labels = Vec::new();
            for dep_id in &station.depends_on {
                if let Some(dep) = plan
                    .chapters
                    .iter()
                    .flat_map(|c| c.stations.iter())
                    .find(|s| s.id == *dep_id)
                {
                    let mark = if dep.is_done() { " ✓" } else { "" };
                    let day_tag = match ui {
                        UiLang::Zh => format!("D{}", dep.effective_day()),
                        UiLang::Es => format!("D{}", dep.effective_day()),
                    };
                    labels.push(format!("{day_tag}·{}{mark}", dep.short_name));
                }
            }
            if labels.is_empty() {
                None
            } else {
                Some(match ui {
                    UiLang::Zh => format!("前置节点：{}", labels.join("、")),
                    UiLang::Es => format!("Requisitos: {}", labels.join(", ")),
                })
            }
        } else {
            None
        };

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
                            .child(station.title.clone()),
                    )
                    .child(div().text_xs().text_color(muted).child(day_meta))
                    .when_some(prereq_note, |col, note| {
                        col.child(div().text_xs().text_color(muted).child(note))
                    }),
            )
            .when(station_done && !can_edit_completed, |view| {
                view.child(
                    self.button(
                        "plan-edit-station",
                        ui.text("更正标记", "Corregir marcas"),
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
                    .child(ui.text("✓ 本周已完成", "✓ Semana completada")),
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
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_sm()
                    .text_color(ink)
                    .child(station.goal.clone()),
            )
            .child({
                let done = station.done_count();
                let total = station.items.len();
                let progress = if remaining_next.is_some() {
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
                };
                div().text_xs().text_color(muted).child(progress)
            });

        let expanded = self.study_plan.map_open || editing || !selected_is_active || plan_complete;
        let mut tasks = div().flex().flex_col().gap_3();
        for (ii, item) in station.items.iter().enumerate() {
            let item_id = item.id.clone();
            let mins = display_minutes(item);
            let focused =
                !item.done && can_change && station.items.iter().position(|i| !i.done) == Some(ii);
            let mut row = div()
                .flex()
                .flex_col()
                .gap_3()
                .w_full()
                .p_3()
                .rounded_xl()
                .border_1()
                .border_color(if focused {
                    cx.theme().primary.opacity(0.42)
                } else {
                    cx.theme().border
                })
                .bg(if focused {
                    cx.theme().primary.opacity(0.06)
                } else if item.done {
                    cx.theme().secondary.opacity(0.6)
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
                                .text_base()
                                .font_semibold()
                                .text_color(if item.done { muted } else { ink })
                                .child(item.title.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px_2()
                                .py_0p5()
                                .rounded_full()
                                .bg(cx.theme().secondary)
                                .text_xs()
                                .font_medium()
                                .text_color(if item.done { muted } else { ink })
                                .child(format!("{mins} {}", ui.text("分钟", "min"))),
                        ),
                );
            let mut actions = div().flex().flex_wrap().items_center().gap_2();
            let can_toggle = can_change || can_edit_completed;
            let check_label = if item.done {
                ui.text("✓ 已完成", "✓ Hecha")
            } else {
                ui.text("标记完成", "Marcar hecha")
            };
            let jump = item.material_ref.as_ref().map(|mref| {
                let label = match ui {
                    UiLang::Zh => format!("↗ {}", mref.short_label_zh()),
                    UiLang::Es => format!("↗ {}", mref.short_label_es()),
                };
                (format!("plan-task-open-{ii}"), label, mref.clone())
            });
            if item.done {
                if can_toggle {
                    actions = actions.child(
                        self.button(
                            format!("plan-task-check-{ii}"),
                            check_label,
                            Action::StudyPlan(Command::ToggleItem(item_id)),
                            cx,
                        )
                        .selected(true),
                    );
                } else {
                    actions = actions.child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().primary)
                            .child(check_label),
                    );
                }
                if let Some((id, label, mref)) = jump {
                    actions = actions.child(
                        self.button(id, label, Action::StudyPlan(Command::OpenRef(mref)), cx)
                            .outline(),
                    );
                }
            } else if can_toggle {
                if let Some((id, label, mref)) = jump {
                    if can_change {
                        actions = actions.child(
                            self.button(
                                id,
                                if focused {
                                    ui.text("继续学习", "Continuar").to_string()
                                } else {
                                    label
                                },
                                Action::StudyPlan(Command::OpenRef(mref)),
                                cx,
                            )
                            .when(focused, |b| b.primary().h(px(36.)).px_4())
                            .when(!focused, |b| b.outline()),
                        );
                        actions = actions.child(
                            self.button(
                                format!("plan-task-check-{ii}"),
                                check_label,
                                Action::StudyPlan(Command::ToggleItem(item_id)),
                                cx,
                            )
                            .outline(),
                        );
                    } else {
                        actions = actions.child(
                            self.button(
                                format!("plan-task-check-{ii}"),
                                check_label,
                                Action::StudyPlan(Command::ToggleItem(item_id)),
                                cx,
                            )
                            .outline(),
                        );
                        actions = actions.child(
                            self.button(id, label, Action::StudyPlan(Command::OpenRef(mref)), cx)
                                .outline(),
                        );
                    }
                } else {
                    actions = actions.child(
                        self.button(
                            format!("plan-task-check-{ii}"),
                            check_label,
                            Action::StudyPlan(Command::ToggleItem(item_id)),
                            cx,
                        )
                        .primary(),
                    );
                }
            } else {
                actions = actions.child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(ui.text("待完成", "Pendiente")),
                );
                if let Some((id, label, mref)) = jump {
                    actions = actions.child(
                        self.button(id, label, Action::StudyPlan(Command::OpenRef(mref)), cx)
                            .outline(),
                    );
                }
            }
            row = row
                .when(!expanded, |v| {
                    v.flex_row()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .border_0()
                        .border_b_1()
                        .rounded_none()
                        .bg(cx.theme().background)
                        .py_5()
                })
                .child(actions);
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
            .when(!expanded, |v| v.border_0().p_0())
            .when(expanded, |v| v.child(detail_header).child(week_block))
            .when_some(notice, |view, notice| view.child(notice))
            .child(meta)
            .child(tasks);
        let generic_timed_reason = matches!(
            station.reason.as_str(),
            "每日预算已拆成 10–45 分钟的任务块，并轮换使用本机真实材料。"
                | "Presupuesto diario dividido en bloques de 10–45 min y materiales reales rotados de tu biblioteca."
        );
        if expanded && !station.reason.is_empty() && !generic_timed_reason {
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
        let body = if !expanded {
            div().child(detail)
        } else if two_column {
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
            .when(!expanded, |v| v.border_0().p_0())
            .child(top_bar)
            .when(!plan_complete && !editing, |v| {
                v.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .flex_wrap()
                        .child(div().text_size(px(24.)).font_semibold().child(
                            if selected_is_active {
                                ui.text("今日学习", "Hoy")
                            } else {
                                ui.text("查看任务", "Tareas")
                            },
                        ))
                        .child(if selected_is_active {
                            Button::new("toggle-plan-map")
                                .label(if expanded {
                                    ui.text("收起路线图", "Ocultar ruta")
                                } else {
                                    ui.text("查看路线图", "Ver ruta")
                                })
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.study_plan.map_open = !this.study_plan.map_open;
                                    cx.notify();
                                }))
                        } else {
                            self.button(
                                "resume-study-plan",
                                ui.text("回到当前进度", "Volver al progreso"),
                                Action::StudyPlan(Command::SelectDay(
                                    active_chapter_idx,
                                    active_station_idx,
                                )),
                                cx,
                            )
                            .primary()
                        }),
                )
            })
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
