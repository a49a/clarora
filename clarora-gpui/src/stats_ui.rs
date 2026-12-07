//! Statistics page cards, charts and distraction-rate summary.
use super::*;

pub(super) fn content(app: &AppView, cx: &mut Context<AppView>) -> Div {
    let mut content = div();
    let rows = &app.data.stats;
    let range = app.stats.range;
    let days = match range {
        0 => 1,
        1 => 7,
        2 => 14,
        _ => 0,
    };
    let today = clarora_gpui::data::current_study_date();
    let in_range = |day: &str| {
        range == 3
            || chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
                .is_ok_and(|date| date <= today && date > today - chrono::Duration::days(days))
    };
    let focus_minutes: f64 = if range == 3 {
        app.data.focus_minutes
    } else {
        app.data
            .focus_by_day
            .iter()
            .filter(|(day, _)| in_range(day))
            .map(|(_, minutes)| *minutes)
            .sum()
    };
    let focus_distractions: u64 = if range == 3 {
        app.data.focus_distractions
    } else {
        app.data
            .focus_distractions_by_day
            .iter()
            .filter(|(day, _)| in_range(day))
            .map(|(_, count)| *count)
            .sum()
    };
    let listening: f64 = rows
        .iter()
        .filter(|row| in_range(&text(row, "day")))
        .filter_map(|r| r["listen_seconds"].as_f64())
        .sum();
    let review: f64 = rows
        .iter()
        .filter(|row| in_range(&text(row, "day")))
        .filter_map(|r| r["review_count"].as_f64())
        .sum();
    let pomodoro: f64 = rows
        .iter()
        .filter(|row| in_range(&text(row, "day")))
        .filter_map(|r| r["pomodoro_count"].as_f64())
        .sum();
    let range_label = match range {
        0 => "今日",
        1 => "近 7 天",
        2 => "近 14 天",
        _ => "累计",
    };
    let average_interval = if focus_distractions == 0 {
        "暂无分心".to_string()
    } else {
        format!("{:.1} 分钟", focus_minutes / focus_distractions as f64)
    };
    let mut ranges = div().flex().gap_2().flex_wrap();
    for (value, label) in [(0, "今日"), (1, "近 7 天"), (2, "近 14 天"), (3, "全部")] {
        ranges = ranges.child(
            app.button(
                format!("stats-range-{value}"),
                label,
                Action::StatsRange(value),
                cx,
            )
            .small()
            .outline()
            .selected(range == value),
        );
    }
    content = content.child(ranges).child(
        div()
            .flex()
            .gap_4()
            .flex_wrap()
            .child(
                panel(cx)
                    .child(format!("{range_label}专注"))
                    .child(format!("{focus_minutes:.1} 分钟")),
            )
            .child(
                panel(cx)
                    .child(format!("{range_label}平均分心间隔"))
                    .child(average_interval),
            )
            .child(
                panel(cx)
                    .child(format!("{range_label}媒体播放"))
                    .child(format!("{:.1} 分钟", listening / 60.)),
            )
            .child(
                panel(cx)
                    .child(format!("{range_label}复习卡片"))
                    .child(format!("{review:.0} 张")),
            )
            .child(
                panel(cx)
                    .child(format!("{range_label}完成番茄钟"))
                    .child(format!("{pomodoro:.0} 轮")),
            ),
    );
    let selected_day = if app.stats.day.is_empty() {
        clarora_gpui::data::current_study_day()
    } else {
        app.stats.day.clone()
    };
    let selected_date = chrono::NaiveDate::parse_from_str(&selected_day, "%Y-%m-%d")
        .unwrap_or_else(|_| clarora_gpui::data::current_study_date());
    let mut day_nav = div().flex().items_center().gap_2().flex_wrap();
    let previous = (selected_date - chrono::Duration::days(1))
        .format("%Y-%m-%d")
        .to_string();
    let next = (selected_date + chrono::Duration::days(1))
        .format("%Y-%m-%d")
        .to_string();
    day_nav = day_nav
        .child(
            app.button(
                "stats-day-prev",
                "‹ 前一天",
                Action::StatsDay(previous.clone()),
                cx,
            )
            .small()
            .outline(),
        )
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!("{selected_day} 学习日")),
        )
        .child(
            app.button(
                "stats-day-next",
                "后一天 ›",
                Action::StatsDay(next.clone()),
                cx,
            )
            .small()
            .outline(),
        )
        .child(
            app.button(
                "stats-day-today",
                "今天",
                Action::StatsDay(String::new()),
                cx,
            )
            .small()
            .outline()
            .selected(selected_day == clarora_gpui::data::current_study_day()),
        );
    content = content
        .child(hourly_focus_panel(app, today, &selected_day, cx))
        .child(day_nav)
        .child(focus_periods_panel(app, &selected_day, cx));
    let mut heatmap = div().flex().gap_1().flex_wrap().max_w(px(650.));
    for day in (0..119).rev() {
        let date = (today - chrono::Duration::days(day))
            .format("%Y-%m-%d")
            .to_string();
        let count = rows
            .iter()
            .find(|r| text(r, "day") == date)
            .and_then(|r| r["review_count"].as_f64())
            .unwrap_or(0.);
        heatmap = heatmap.child(div().size(px(20.)).rounded_sm().bg(rgb(if count > 30. {
            0x17604c
        } else if count > 10. {
            0x459d7a
        } else if count > 0. {
            0x9ed6b5
        } else {
            0xe6e9e4
        })));
    }
    content = content.child("最近 17 周复习热力图").child(heatmap);
    let days = (0..14)
        .rev()
        .map(|day| {
            (today - chrono::Duration::days(day))
                .format("%Y-%m-%d")
                .to_string()
        })
        .collect::<Vec<_>>();
    let media_days = days
        .iter()
        .map(|date| {
            let seconds = rows
                .iter()
                .find(|r| text(r, "day") == *date)
                .and_then(|r| r["listen_seconds"].as_f64())
                .unwrap_or(0.);
            (date.clone(), seconds / 60.)
        })
        .collect::<Vec<_>>();
    let focus_days = days
        .iter()
        .map(|date| {
            (
                date.clone(),
                app.data.focus_by_day.get(date).copied().unwrap_or(0.),
            )
        })
        .collect::<Vec<_>>();
    content = content
        .child("最近 14 天专注时长")
        .child(daily_minutes_chart(cx, &focus_days, 10.))
        .child("最近 14 天媒体播放时长")
        .child(daily_minutes_chart(cx, &media_days, 10.))
        .child("各音频累计播放时长（前 10）")
        .child(audio_playback_stats(app, cx))
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child("各音频累计播放时长不受上方统计范围影响；删除音频后对应记录会一并移除。学习日按凌晨 4 点切换，0–4 点的记录归前一天，00:00–04:00 的时间在专注时段中标记为「次日」。专注时段按开始/暂停/继续/结束的真实时间记录，正在进行的一轮实时显示「专注中」；跨 4 点的连续时段会分别计入相邻两个学习日，但仍属于同一轮。专注时长按每轮「结束本轮」的实际时长统计；媒体播放只累计未暂停的音频或视频。阅读、写作、口语、暂停和冥想不计入媒体播放。平均分心间隔 = 所选范围内已结束专注轮次的实际总时长 ÷ 分心总次数；上方卡片随范围切换。"),
        );
    let attempts = &app.data.speaking;
    let mut trend = div().flex().gap_2().items_end().h(px(140.));
    for record in attempts.iter().rev() {
        let accuracy = record["score"]["accuracy"]
            .as_f64()
            .or_else(|| record["accuracy"].as_f64().map(|v| v * 100.))
            .unwrap_or(0.);
        trend = trend.child(
            div()
                .flex()
                .flex_col()
                .justify_end()
                .items_center()
                .gap_1()
                .child(format!("{accuracy:.0}%"))
                .child(
                    div()
                        .w(px(20.))
                        .h(px(accuracy.clamp(2., 100.) as f32))
                        .bg(cx.theme().primary),
                ),
        );
    }
    content = content.child("最近 20 次跟读准确度").child(trend);

    for row in rows.iter().rev().take(14) {
        content = content.child(format!(
            "{} · 复习 {} · 媒体 {:.1} 分钟",
            text(row, "day"),
            text(row, "review_count"),
            row["listen_seconds"].as_f64().unwrap_or(0.) / 60.
        ));
    }
    content
}

#[derive(Clone)]
struct TimelineBlock {
    start: f32,
    width: f32,
    pause: bool,
    ongoing: bool,
    clipped_start: bool,
    clipped_end: bool,
}

fn timeline_blocks(
    segments: &[clarora_gpui::focus_periods::Segment],
    day: &str,
) -> (Vec<TimelineBlock>, u64, u64, usize) {
    use clarora_gpui::focus_periods;
    let Some((day_start, day_end)) = focus_periods::day_bounds(day) else {
        return (vec![], 0, 0, 0);
    };
    let span = (day_end - day_start).max(1) as f64;
    let now = clarora_gpui::focus_timer::now_ms();
    let mut blocks = vec![];
    let mut focus_ms = 0;
    let mut pause_ms = 0;
    let mut rounds = std::collections::BTreeSet::new();
    for segment in segments {
        let Some(view) = focus_periods::clip_to_day(segment, day, now) else {
            continue;
        };
        rounds.insert(segment.round_id.clone());
        focus_ms += view.focus_ms();
        pause_ms += view.pause_ms();
        let start = (view.start_ms - day_start) as f64 / span;
        let width = (view.end_ms - view.start_ms) as f64 / span;
        blocks.push(TimelineBlock {
            start: start as f32,
            width: width.max(0.002) as f32,
            pause: !segment.is_focus(),
            ongoing: view.ongoing,
            clipped_start: view.clipped_start,
            clipped_end: view.clipped_end,
        });
    }
    blocks.sort_by(|a, b| a.pause.cmp(&b.pause));
    (blocks, focus_ms, pause_ms, rounds.len())
}

fn timeline_track(
    blocks: &[TimelineBlock],
    legacy: &[(u64, u64, u64)],
    day: &str,
    height: f32,
    cx: &Context<AppView>,
) -> Div {
    use clarora_gpui::focus_periods;
    let Some((day_start, day_end)) = focus_periods::day_bounds(day) else {
        return div();
    };
    let span = (day_end - day_start).max(1) as f64;
    let now = clarora_gpui::focus_timer::now_ms();
    let mut track = div()
        .relative()
        .w_full()
        .h(px(height))
        .min_w_0()
        .rounded_lg()
        .bg(cx.theme().muted);
    for tick in 1..6 {
        let fraction = tick as f32 / 6.;
        track = track.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(fraction))
                .w(px(1.))
                .bg(cx.theme().border.opacity(0.7)),
        );
    }
    let inner_height = (height - 6.).max(6.);
    for block in blocks {
        let color = if block.pause {
            cx.theme().warning
        } else {
            cx.theme().primary
        };
        let block_height = if block.pause {
            inner_height * 0.62
        } else {
            inner_height
        };
        let mut element = div()
            .absolute()
            .bottom(px(3.))
            .left(relative(block.start))
            .w(relative(block.width))
            .min_w(px(3.))
            .h(px(block_height))
            .rounded_md()
            .bg(if block.ongoing {
                color
            } else if block.pause {
                color.opacity(0.35)
            } else {
                color.opacity(0.8)
            });
        if block.clipped_start {
            element = element.child(
                div()
                    .absolute()
                    .left(px(1.))
                    .top_0()
                    .text_xs()
                    .text_color(cx.theme().background)
                    .child("⇠"),
            );
        }
        if block.ongoing {
            element = element.border_r_2().border_color(cx.theme().background);
        }
        if block.clipped_end {
            element = element.child(
                div()
                    .absolute()
                    .right(px(1.))
                    .top_0()
                    .text_xs()
                    .text_color(cx.theme().background)
                    .child("⇢"),
            );
        }
        track = track.child(element);
    }
    for (ended, _actual, _) in legacy {
        if *ended < day_start || *ended >= day_end {
            continue;
        }
        let left = (*ended - day_start) as f64 / span;
        track = track.child(
            div()
                .absolute()
                .top(px(height / 2. - 4.))
                .left(relative(left as f32))
                .w(px(8.))
                .h(px(8.))
                .ml(px(-4.))
                .rounded_full()
                .border_1()
                .border_color(cx.theme().muted_foreground),
        );
    }
    if now >= day_start && now < day_end {
        let left = (now - day_start) as f64 / span;
        track = track.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(left as f32))
                .w(px(1.))
                .bg(cx.theme().danger),
        );
    }
    track
}

fn hourly_focus_panel(
    app: &AppView,
    today: chrono::NaiveDate,
    selected_day: &str,
    cx: &mut Context<AppView>,
) -> Div {
    use clarora_gpui::focus_periods::{
        CLOCK_HOUR_MS, format_duration, hourly_focus, legacy_rounds_for_day, parse,
    };
    let theme = cx.theme().clone();
    let segments = parse(&app.data.focus_segments);
    let segmented = segments
        .iter()
        .map(|segment| segment.round_id.clone())
        .collect();
    let now = clarora_gpui::focus_timer::now_ms();
    let row = || div().flex().items_center().gap(px(3.));
    let date_cell = || {
        div()
            .w(px(80.))
            .flex_shrink_0()
            .text_xs()
            .whitespace_nowrap()
    };
    let hour_cell = || div().flex_1().min_w_0();
    let mut group_labels = row().child(date_cell());
    let mut header = row().child(date_cell().child("学习日"));
    for index in 0..24 {
        let label = match index {
            0 => "当日",
            20 => "次日",
            _ => "",
        };
        group_labels = group_labels.child(hour_cell().relative().h(px(16.)).when(
            !label.is_empty(),
            |cell| {
                cell.child(
                    div()
                        .absolute()
                        .left_0()
                        .w(px(48.))
                        .text_xs()
                        .whitespace_nowrap()
                        .child(label),
                )
            },
        ));
        header = header.child(
            hour_cell()
                .text_center()
                .text_xs()
                .child(format!("{:02}", (index + 4) % 24)),
        );
    }
    let mut matrix = div()
        .flex()
        .flex_col()
        .min_w(px(716.))
        .gap(px(3.))
        .child(group_labels)
        .child(header);
    let mut detail = "点选任意小时查看已专注和未记录的时长。".to_owned();

    for offset in (0..14).rev() {
        let date = (today - chrono::Duration::days(offset)).to_string();
        let selected = date == selected_day;
        let has_legacy =
            !legacy_rounds_for_day(&app.data.focus_sessions, &date, &segmented).is_empty();
        let date_label = format!(
            "{}{}{}",
            &date[5..],
            if offset == 0 { " 今" } else { "" },
            if has_legacy { " *" } else { "" },
        );
        let date_to_select = date.clone();
        let mut day_row = row().child(
            date_cell()
                .id(("focus-date", offset as usize))
                .rounded_sm()
                .px_1()
                .when(selected, |label| label.bg(theme.accent))
                .cursor_pointer()
                .child(date_label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.handle(Action::StatsDay(date_to_select.clone()), window, cx);
                })),
        );
        for (index, hour) in hourly_focus(&segments, &date, now).into_iter().enumerate() {
            let clock = (index + 4) % 24;
            let prefix = if index >= 20 { "次日 " } else { "" };
            let status = if hour.duration_ms == 0 {
                "本地时钟跳过此时段".into()
            } else if hour.elapsed_ms == 0 {
                "尚未到达".into()
            } else {
                let partial = if hour.elapsed_ms < hour.duration_ms {
                    "截至现在 · "
                } else {
                    ""
                };
                let legacy = if has_legacy {
                    " · 当日有旧记录，小时分布不完整"
                } else {
                    ""
                };
                let adjusted = if hour.duration_ms == CLOCK_HOUR_MS {
                    ""
                } else {
                    "时钟调整 · "
                };
                format!(
                    "{adjusted}{partial}专注 {} · 未记录 {}{legacy}",
                    format_duration(hour.focus_ms),
                    format_duration(hour.elapsed_ms - hour.focus_ms),
                )
            };
            let description = format!(
                "{date} · {prefix}{clock:02}:00–{:02}:00 · {status}",
                (clock + 1) % 24,
            );
            let active = selected && app.stats.hour == Some(index);
            if active {
                detail.clone_from(&description);
            }
            let ratio = |ms| ms as f32 / CLOCK_HOUR_MS as f32;
            let elapsed_end = hour.elapsed_spans.last().map_or(0, |span| span.end);
            let date_to_select = date.clone();
            day_row = day_row.child(
                hour_cell()
                    .id(("focus-hour", offset as usize * 24 + index))
                    .h(px(17.))
                    .relative()
                    .overflow_hidden()
                    .cursor_pointer()
                    .rounded_sm()
                    .border_1()
                    .border_color(if active {
                        theme.foreground
                    } else {
                        theme.border
                    })
                    .hover(|cell| cell.border_color(theme.foreground))
                    .bg(theme.background)
                    .children(hour.elapsed_spans.iter().map(|span| {
                        div()
                            .absolute()
                            .left(relative(ratio(span.start)))
                            .top_0()
                            .bottom_0()
                            .w(relative(ratio(span.end - span.start)))
                            .bg(theme.muted)
                    }))
                    .children(hour.focus_spans.iter().map(|span| {
                        div()
                            .absolute()
                            .left(relative(ratio(span.start)))
                            .top_0()
                            .bottom_0()
                            .w(relative(ratio(span.end - span.start)))
                            .min_w(px(1.))
                            .bg(theme.primary)
                    }))
                    .when(
                        elapsed_end < CLOCK_HOUR_MS
                            && (hour.elapsed_ms < hour.duration_ms || hour.duration_ms == 0),
                        |cell| {
                            cell.child(
                                div()
                                    .absolute()
                                    .right_0()
                                    .top_0()
                                    .bottom_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(relative(ratio(CLOCK_HOUR_MS - elapsed_end)))
                                    .overflow_hidden()
                                    .bg(theme.muted_foreground.opacity(0.07))
                                    .text_xs()
                                    .text_color(theme.muted_foreground.opacity(0.75))
                                    .child(if hour.duration_ms == 0 { "×" } else { "╱" }),
                            )
                        },
                    )
                    .tooltip(move |window, cx| Tooltip::new(description.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.handle(Action::StatsDay(date_to_select.clone()), window, cx);
                        this.stats.hour = Some(index);
                        cx.notify();
                    })),
            );
        }
        matrix = matrix.child(day_row);
    }

    panel(cx)
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child("每日空闲时段"),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("近 14 天 · 每格从 00 分到 59 分 · 绿色为专注，斜线为尚未到达"),
        )
        .child(
            div()
                .id("hourly-focus-scroll")
                .w_full()
                .overflow_x_scroll()
                .child(matrix),
        )
        .child(div().text_sm().child(detail))
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("空闲指未记录专注的时间。带 * 的日期含旧记录，只有结束时间和时长。"),
        )
}

fn focus_periods_panel(app: &AppView, day: &str, cx: &Context<AppView>) -> Div {
    use clarora_gpui::focus_periods;
    let segments = focus_periods::parse(&app.data.focus_segments);
    let (blocks, focus_ms, pause_ms, rounds) = timeline_blocks(&segments, day);
    let segmented: std::collections::BTreeSet<String> = segments
        .iter()
        .map(|segment| segment.round_id.clone())
        .collect();
    let legacy = focus_periods::legacy_rounds_for_day(&app.data.focus_sessions, day, &segmented);
    let legacy_total: u64 = legacy.iter().map(|(_, _, actual)| *actual).sum();
    let legacy_marks: Vec<(u64, u64, u64)> = legacy
        .iter()
        .map(|(_, ended, actual)| (*ended, *actual, 0))
        .collect();
    let timeline = timeline_track(&blocks, &legacy_marks, day, 34., cx);
    let mut ticks = div()
        .flex()
        .justify_between()
        .w_full()
        .text_xs()
        .text_color(cx.theme().muted_foreground);
    for label in [
        "04:00", "08:00", "12:00", "16:00", "20:00", "次日00", "次日04",
    ] {
        ticks = ticks.child(label);
    }
    let summary = format!(
        "{} · {} 轮 · 专注 {} · 轮内暂停 {} · 旧记录 {}",
        day,
        rounds,
        focus_periods::format_duration(focus_ms + legacy_total),
        focus_periods::format_duration(pause_ms),
        legacy.len()
    );
    panel(cx)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(div().font_weight(FontWeight::SEMIBOLD).child("专注时段"))
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(summary),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child("04:00 — 次日 04:00 时间轴")
                .child(timeline)
                .child(ticks)
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("▮ 专注")
                        .child("▯ 轮内暂停")
                        .child("● 旧记录结束")
                        .child("红线 现在"),
                ),
        )
}

fn audio_playback_stats(app: &AppView, cx: &Context<AppView>) -> Div {
    if app.data.audio_stats.is_empty() {
        return div()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child("暂无音频播放记录。");
    }
    let maximum = app
        .data
        .audio_stats
        .iter()
        .filter_map(|row| row["seconds"].as_f64())
        .fold(0., f64::max);
    let mut list = div().flex().flex_col().gap_2().max_w(px(680.));
    for row in app.data.audio_stats.iter().take(10) {
        let name = row["name"].as_str().unwrap_or("未命名音频");
        let seconds = row["seconds"].as_f64().unwrap_or(0.);
        let ratio = if maximum > 0. {
            (seconds / maximum).clamp(0., 1.) as f32
        } else {
            0.
        };
        list = list.child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .truncate()
                        .child(name.to_string()),
                )
                .child(
                    div()
                        .w(px(100.))
                        .flex_shrink_0()
                        .h(px(8.))
                        .rounded_full()
                        .bg(cx.theme().muted)
                        .child(
                            div()
                                .h_full()
                                .w(relative(ratio))
                                .rounded_full()
                                .bg(cx.theme().primary),
                        ),
                )
                .child(
                    div()
                        .w(px(72.))
                        .text_right()
                        .text_sm()
                        .child(format!("{:.1} 分钟", seconds / 60.)),
                ),
        );
    }
    list
}

fn daily_minutes_chart(cx: &Context<AppView>, days: &[(String, f64)], floor: f64) -> Div {
    let maximum = days
        .iter()
        .map(|(_, minutes)| *minutes)
        .fold(floor, f64::max);
    let mut chart = div().flex().gap_1().items_end().h(px(140.));
    for (day, minutes) in days {
        chart = chart.child(
            div()
                .flex()
                .flex_col()
                .justify_end()
                .items_center()
                .w(px(45.))
                .gap_1()
                .child(format!("{:.0}m", minutes))
                .child(
                    div()
                        .w(px(24.))
                        .h(px(if *minutes > 0. {
                            (minutes / maximum * 100.).max(2.) as f32
                        } else {
                            0.
                        }))
                        .bg(cx.theme().primary),
                )
                .child(day[5..].to_string()),
        );
    }
    chart
}
