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
        .child(focus_calendar_panel(app, today, &selected_day, cx))
        .child(day_nav);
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

const CALENDAR_AXIS_WIDTH: f32 = 48.;
const CALENDAR_DAY_WIDTH: f32 = 96.;
const CALENDAR_HOUR_HEIGHT: f32 = 20.;
const CALENDAR_HEADER_HEIGHT: f32 = 44.;

fn calendar_minutes(ms: u64) -> String {
    format!("{:.0} 分钟", ms as f64 / 60_000.)
}

fn calendar_minutes_1(ms: u64) -> String {
    format!("{:.1} 分钟", ms as f64 / 60_000.)
}

fn weekday_cn(date: chrono::NaiveDate) -> &'static str {
    use chrono::Datelike;
    match date.weekday() {
        chrono::Weekday::Mon => "周一",
        chrono::Weekday::Tue => "周二",
        chrono::Weekday::Wed => "周三",
        chrono::Weekday::Thu => "周四",
        chrono::Weekday::Fri => "周五",
        chrono::Weekday::Sat => "周六",
        chrono::Weekday::Sun => "周日",
    }
}

/// Google Calendar style focus week: dates run left to right and every day is
/// one continuous 04:00 → next 04:00 track. Continuous focus is drawn as a
/// single rounded band positioned by its real timestamps, so crossing an hour
/// never breaks the block.
fn focus_calendar_panel(
    app: &AppView,
    today: chrono::NaiveDate,
    selected_day: &str,
    cx: &mut Context<AppView>,
) -> Div {
    use clarora_gpui::focus_periods::{
        clip_to_day, continuous_focus_blocks, format_duration, hourly_focus, legacy_rounds_for_day,
        parse,
    };
    let theme = cx.theme().clone();
    let now = clarora_gpui::focus_timer::now_ms();
    let segments = parse(&app.data.focus_segments);
    let segmented: std::collections::BTreeSet<String> = segments
        .iter()
        .map(|segment| segment.round_id.clone())
        .collect();
    let days = if app.stats.calendar_days == 14 {
        14u8
    } else {
        7u8
    };
    let dates = (0..days)
        .rev()
        .map(|offset| {
            let date = today - chrono::Duration::days(i64::from(offset));
            (date.format("%Y-%m-%d").to_string(), date)
        })
        .collect::<Vec<_>>();
    let body_height = 24. * CALENDAR_HOUR_HEIGHT;

    let mut toggle = div().flex().items_center().gap_1();
    for choice in [7u8, 14u8] {
        toggle = toggle.child(
            Button::new(ElementId::Name(format!("stats-calendar-{choice}").into()))
                .label(format!("近 {choice} 天"))
                .small()
                .outline()
                .selected(days == choice)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.stats.calendar_days = choice;
                    cx.notify();
                })),
        );
    }

    let axis = div()
        .w(px(CALENDAR_AXIS_WIDTH))
        .flex_shrink_0()
        .relative()
        .h(px(body_height))
        .children((0..24).step_by(2).map(|hour| {
            let clock = (hour + 4) % 24;
            div()
                .absolute()
                .left_0()
                .top(px(hour as f32 * CALENDAR_HOUR_HEIGHT + 1.))
                .h(px(14.))
                .w_full()
                .pr_1()
                .text_xs()
                .text_right()
                .text_color(theme.muted_foreground)
                .child(format!("{clock:02}:00"))
        }));

    let today_label = today.format("%Y-%m-%d").to_string();
    let mut header = div()
        .flex()
        .h(px(CALENDAR_HEADER_HEIGHT))
        .child(div().w(px(CALENDAR_AXIS_WIDTH)).flex_shrink_0());
    for (index, (date, naive)) in dates.iter().enumerate() {
        let is_today = date == &today_label;
        let selected = date == selected_day;
        let has_legacy =
            !legacy_rounds_for_day(&app.data.focus_sessions, date, &segmented).is_empty();
        let marks = [
            if is_today { "今" } else { "" },
            if has_legacy { "*" } else { "" },
        ]
        .into_iter()
        .filter(|mark| !mark.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
        let subtitle = if marks.is_empty() {
            weekday_cn(*naive).to_string()
        } else {
            format!("{} {marks}", weekday_cn(*naive))
        };
        let date_to_select = date.clone();
        header = header.child(
            div()
                .id(("focus-cal-date", index))
                .w(px(CALENDAR_DAY_WIDTH))
                .flex_shrink_0()
                .px_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(1.))
                .rounded_md()
                .when(selected, |cell| cell.bg(theme.accent))
                .hover(|cell| cell.bg(theme.accent.opacity(0.65)))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.handle(Action::StatsDay(date_to_select.clone()), window, cx);
                    this.stats.focus_block = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if selected {
                            theme.accent_foreground
                        } else {
                            theme.foreground
                        })
                        .child(date[5..].to_string()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(if selected {
                            theme.accent_foreground
                        } else {
                            theme.muted_foreground
                        })
                        .child(subtitle),
                ),
        );
    }

    let mut body = div().flex().h(px(body_height)).child(axis);
    for (index, (date, _)) in dates.iter().enumerate() {
        body = body.child(calendar_day_track(
            app,
            &segments,
            &segmented,
            date,
            selected_day,
            index,
            now,
            body_height,
            &theme,
            cx,
        ));
    }

    let grid = div()
        .flex()
        .flex_col()
        .min_w(px(
            CALENDAR_AXIS_WIDTH + f32::from(days) * CALENDAR_DAY_WIDTH
        ))
        .child(header)
        .child(body);

    let mut selected_rounds = std::collections::BTreeSet::new();
    let mut selected_pause_ms = 0u64;
    for segment in &segments {
        if let Some(view) = clip_to_day(segment, selected_day, now) {
            selected_rounds.insert(segment.round_id.clone());
            selected_pause_ms += view.pause_ms();
        }
    }
    let selected_focus_ms: u64 = continuous_focus_blocks(&segments, selected_day, now)
        .iter()
        .map(|block| block.duration_ms)
        .sum();
    let selected_legacy = legacy_rounds_for_day(&app.data.focus_sessions, selected_day, &segmented);
    let selected_legacy_total: u64 = selected_legacy.iter().map(|(_, _, actual)| *actual).sum();
    let summary = format!(
        "{} · {} 轮 · 专注 {} · 轮内暂停 {} · 旧记录 {}",
        selected_day,
        selected_rounds.len(),
        format_duration(selected_focus_ms + selected_legacy_total),
        format_duration(selected_pause_ms),
        selected_legacy.len(),
    );

    let selected_blocks = continuous_focus_blocks(&segments, selected_day, now);
    let mut detail = "点选日期或时段查看详情；点击绿色专注块查看完整连续专注。".to_owned();
    if let Some((block_day, start, end)) = &app.stats.focus_block {
        if block_day == selected_day
            && let Some(block) = selected_blocks
                .iter()
                .find(|block| block.start_ms == *start && block.end_ms == *end)
        {
            detail = format!(
                "{} · 连续专注 {}–{}（共 {}{}）",
                selected_day,
                clarora_gpui::focus_periods::display_time(block.start_ms, selected_day),
                clarora_gpui::focus_periods::display_time(block.end_ms, selected_day),
                calendar_minutes_1(block.duration_ms),
                if block.ongoing { " · 进行中" } else { "" },
            );
        }
    } else if let Some(hour) = app.stats.hour {
        let hours = hourly_focus(&segments, selected_day, now);
        if let Some(view) = hours.get(hour) {
            let clock = (hour + 4) % 24;
            let prefix = if hour >= 20 { "次日 " } else { "" };
            let status = if view.duration_ms == 0 {
                "本地时钟跳过此时段".to_owned()
            } else if view.elapsed_ms == 0 {
                "尚未到达".to_owned()
            } else {
                let partial = if view.elapsed_ms < view.duration_ms {
                    "截至现在 · "
                } else {
                    ""
                };
                format!(
                    "{partial}专注 {} · 未记录 {}",
                    calendar_minutes(view.focus_ms),
                    calendar_minutes(view.elapsed_ms.saturating_sub(view.focus_ms)),
                )
            };
            detail = format!(
                "{selected_day} · {prefix}{clock:02}:00–{:02}:00 · {status}",
                (clock + 1) % 24,
            );
        }
    }

    panel(cx)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("专注时间分布"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!(
                                    "近 {days} 天 · 04:00 — 次日 04:00 · 连续专注跨整点不断开"
                                )),
                        ),
                )
                .child(toggle),
        )
        .child(
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(summary),
        )
        .child(
            div()
                .id("focus-calendar-scroll")
                .w_full()
                .overflow_x_scroll()
                .child(grid),
        )
        .child(div().text_sm().child(detail))
        .child(
            div().text_xs().text_color(theme.muted_foreground).child(
                "带 * 的日期含旧记录，只有结束时间和时长；绿色为连续专注，点击可查看完整统计。",
            ),
        )
}

#[allow(clippy::too_many_arguments)]
fn calendar_day_track(
    app: &AppView,
    segments: &[clarora_gpui::focus_periods::Segment],
    segmented: &std::collections::BTreeSet<String>,
    date: &str,
    selected_day: &str,
    column: usize,
    now: u64,
    body_height: f32,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> Div {
    use clarora_gpui::focus_periods::{
        continuous_focus_blocks, day_bounds, display_time, format_duration, hourly_focus,
        legacy_rounds_for_day,
    };
    let Some((day_start, day_end)) = day_bounds(date) else {
        return div();
    };
    let span = (day_end - day_start).max(1) as f64;
    let selected = date == selected_day;
    let hours = hourly_focus(segments, date, now);
    let blocks = continuous_focus_blocks(segments, date, now);
    let legacy = legacy_rounds_for_day(&app.data.focus_sessions, date, segmented);
    let mut track = div()
        .relative()
        .w(px(CALENDAR_DAY_WIDTH))
        .flex_shrink_0()
        .h(px(body_height))
        .border_l_1()
        .border_color(theme.border.opacity(0.5))
        .overflow_hidden()
        .when(selected, |track| track.bg(theme.accent.opacity(0.25)));

    let elapsed = now.clamp(day_start, day_end);
    if elapsed > day_start {
        let fraction = ((elapsed - day_start) as f64 / span) as f32;
        track = track.child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(relative(fraction))
                .bg(theme.muted.opacity(0.5)),
        );
    }
    for hour in 0..=24 {
        let fraction = hour as f32 / 24.;
        track = track.child(
            div()
                .absolute()
                .top(relative(fraction))
                .left_0()
                .right_0()
                .h(px(1.))
                .bg(theme.border.opacity(if hour % 2 == 0 { 0.42 } else { 0.2 })),
        );
    }
    for (hour, view) in hours.iter().enumerate() {
        let clock = (hour + 4) % 24;
        let prefix = if hour >= 20 { "次日 " } else { "" };
        let status = if view.duration_ms == 0 {
            "本地时钟跳过此时段".to_owned()
        } else if view.elapsed_ms == 0 {
            "尚未到达".to_owned()
        } else {
            let partial = if view.elapsed_ms < view.duration_ms {
                "截至现在 · "
            } else {
                ""
            };
            format!(
                "{partial}专注 {} · 未记录 {}",
                calendar_minutes(view.focus_ms),
                calendar_minutes(view.elapsed_ms.saturating_sub(view.focus_ms)),
            )
        };
        let tooltip = format!(
            "{date} · {prefix}{clock:02}:00–{:02}:00 · {status}",
            (clock + 1) % 24,
        );
        let active = selected && app.stats.focus_block.is_none() && app.stats.hour == Some(hour);
        let date_to_select = date.to_string();
        track = track.child(
            div()
                .id(("focus-cal-hour", column * 24 + hour))
                .absolute()
                .top(px(hour as f32 * CALENDAR_HOUR_HEIGHT))
                .left_0()
                .right_0()
                .h(px(CALENDAR_HOUR_HEIGHT))
                .cursor_pointer()
                .when(active, |cell| cell.bg(theme.primary.opacity(0.08)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.handle(Action::StatsDay(date_to_select.clone()), window, cx);
                    this.stats.hour = Some(hour);
                    this.stats.focus_block = None;
                    cx.notify();
                }))
                .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx)),
        );
    }
    for (block_index, block) in blocks.iter().enumerate() {
        let top = (block.start_ms - day_start) as f64 / span;
        let height = (block.end_ms - block.start_ms) as f64 / span;
        let height_px = body_height * height as f32;
        let selected_block = selected
            && app
                .stats
                .focus_block
                .as_ref()
                .is_some_and(|(block_day, start, end)| {
                    block_day == date && *start == block.start_ms && *end == block.end_ms
                });
        let tooltip = format!(
            "连续专注 {}–{} · {}{}",
            display_time(block.start_ms, date),
            display_time(block.end_ms, date),
            calendar_minutes_1(block.duration_ms),
            if block.ongoing { " · 进行中" } else { "" },
        );
        let date_to_select = date.to_string();
        let (block_start, block_end) = (block.start_ms, block.end_ms);
        let mut band = div()
            .id(("focus-cal-block", column * 100 + block_index))
            .absolute()
            .top(relative(top as f32))
            .left(px(3.))
            .w(px(CALENDAR_DAY_WIDTH - 6.))
            .h(relative(height as f32))
            .min_h(px(2.))
            .rounded_md()
            .border_1()
            .border_color(if selected_block {
                theme.foreground
            } else {
                theme.primary
            })
            .bg(if block.ongoing {
                theme.primary
            } else {
                theme.primary.opacity(0.82)
            })
            .cursor_pointer()
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.handle(Action::StatsDay(date_to_select.clone()), window, cx);
                this.stats.focus_block = Some((date_to_select.clone(), block_start, block_end));
                this.stats.hour = None;
                cx.notify();
            }));
        if height_px >= 22. {
            band = band
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.primary_foreground)
                        .child(format!("{:.0}m", block.duration_ms as f64 / 60_000.)),
                );
        }
        track = track.child(band);
    }
    for (legacy_index, (_, ended, actual)) in legacy.iter().enumerate() {
        if *ended < day_start || *ended >= day_end {
            continue;
        }
        let top = (*ended - day_start) as f64 / span;
        let tooltip = format!(
            "旧记录 · 结束 {} · {}",
            display_time(*ended, date),
            format_duration(*actual),
        );
        track = track.child(
            div()
                .id(("focus-cal-legacy", column * 100 + legacy_index))
                .absolute()
                .top(relative(top as f32))
                .left(px(CALENDAR_DAY_WIDTH / 2. - 4.))
                .size(px(8.))
                .rounded_full()
                .border_1()
                .border_color(theme.muted_foreground)
                .bg(theme.background)
                .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx)),
        );
    }
    if now >= day_start && now < day_end {
        let top = (now - day_start) as f64 / span;
        track = track.child(
            div()
                .absolute()
                .top(relative(top as f32))
                .left_0()
                .right_0()
                .h(px(1.5))
                .bg(theme.danger),
        );
    }
    track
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
