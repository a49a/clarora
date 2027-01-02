//! Statistics page cards, charts and distraction-rate summary.
use super::*;
use crate::gpui_component::{
    button::ButtonGroup,
    chart::LineChart,
    collapsible::Collapsible,
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
    live_region::LiveRegion,
    skeleton::Skeleton,
    switch::Switch,
    table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow},
    tag::Tag,
};
use chrono::{Datelike, Offset};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Default)]
struct DailyStat {
    listen_seconds: f64,
    review_count: f64,
    pomodoro_count: f64,
}

fn t(ui: UiLang, zh: &'static str, es: &'static str) -> &'static str {
    ui.text(zh, es)
}

fn weekday_label(ui: UiLang, date: chrono::NaiveDate) -> &'static str {
    use chrono::Datelike;
    match (ui, date.weekday()) {
        (UiLang::Zh, chrono::Weekday::Mon) => "周一",
        (UiLang::Zh, chrono::Weekday::Tue) => "周二",
        (UiLang::Zh, chrono::Weekday::Wed) => "周三",
        (UiLang::Zh, chrono::Weekday::Thu) => "周四",
        (UiLang::Zh, chrono::Weekday::Fri) => "周五",
        (UiLang::Zh, chrono::Weekday::Sat) => "周六",
        (UiLang::Zh, chrono::Weekday::Sun) => "周日",
        (UiLang::Es, chrono::Weekday::Mon) => "lun",
        (UiLang::Es, chrono::Weekday::Tue) => "mar",
        (UiLang::Es, chrono::Weekday::Wed) => "mié",
        (UiLang::Es, chrono::Weekday::Thu) => "jue",
        (UiLang::Es, chrono::Weekday::Fri) => "vie",
        (UiLang::Es, chrono::Weekday::Sat) => "sáb",
        (UiLang::Es, chrono::Weekday::Sun) => "dom",
    }
}

fn weekday_initial(ui: UiLang, date: chrono::NaiveDate) -> &'static str {
    use chrono::Datelike;
    match (ui, date.weekday()) {
        (UiLang::Zh, chrono::Weekday::Mon) => "一",
        (UiLang::Zh, chrono::Weekday::Tue) => "二",
        (UiLang::Zh, chrono::Weekday::Wed) => "三",
        (UiLang::Zh, chrono::Weekday::Thu) => "四",
        (UiLang::Zh, chrono::Weekday::Fri) => "五",
        (UiLang::Zh, chrono::Weekday::Sat) => "六",
        (UiLang::Zh, chrono::Weekday::Sun) => "日",
        (UiLang::Es, chrono::Weekday::Mon) => "L",
        (UiLang::Es, chrono::Weekday::Tue) => "M",
        (UiLang::Es, chrono::Weekday::Wed) => "X",
        (UiLang::Es, chrono::Weekday::Thu) => "J",
        (UiLang::Es, chrono::Weekday::Fri) => "V",
        (UiLang::Es, chrono::Weekday::Sat) => "S",
        (UiLang::Es, chrono::Weekday::Sun) => "D",
    }
}

fn format_minutes(ui: UiLang, minutes: f64) -> String {
    if minutes <= 0. {
        return match ui {
            UiLang::Zh => "0 分钟".into(),
            UiLang::Es => "0 min".into(),
        };
    }
    if minutes < 1. {
        return t(ui, "不足 1 分钟", "Menos de 1 min").to_string();
    }
    let total = minutes.round() as u64;
    let hours = total / 60;
    let mins = total % 60;
    match ui {
        UiLang::Zh if hours > 0 => format!("{hours} 小时 {mins} 分"),
        UiLang::Zh => format!("{mins} 分钟"),
        UiLang::Es if hours > 0 => format!("{hours} h {mins} min"),
        UiLang::Es => format!("{mins} min"),
    }
}

fn format_minutes_compact(ui: UiLang, minutes: f64) -> String {
    if minutes <= 0. {
        return "0".into();
    }
    match ui {
        UiLang::Zh if minutes < 1. => "<1 分".into(),
        UiLang::Zh if minutes >= 60. => format!("{:.1} 小时", minutes / 60.),
        UiLang::Zh => format!("{minutes:.0} 分"),
        UiLang::Es if minutes < 1. => "<1 min".into(),
        UiLang::Es if minutes >= 60. => format!("{:.1} h", minutes / 60.),
        UiLang::Es => format!("{minutes:.0} min"),
    }
}

fn range_span(ui: UiLang, range: u8, today: chrono::NaiveDate) -> String {
    match range {
        3 => t(ui, "全部学习记录", "Todos los registros").to_string(),
        _ => {
            let days = match range {
                0 => 1,
                1 => 7,
                _ => 14,
            };
            let start = today - chrono::Duration::days(days - 1);
            let start_text = start.format("%m-%d").to_string();
            let end_text = today.format("%m-%d").to_string();
            if range == 0 {
                match ui {
                    UiLang::Zh => format!("{end_text} · 今日"),
                    UiLang::Es => format!("{end_text} · Hoy"),
                }
            } else {
                format!("{start_text} — {end_text}")
            }
        }
    }
}

fn metric_card(cx: &Context<AppView>, label: String, value: String, note: String) -> Div {
    let theme = cx.theme();
    div()
        .flex()
        .flex_col()
        .gap_1()
        .flex_1()
        .min_w(px(156.))
        .p_4()
        .rounded_xl()
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.18))
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(label),
        )
        .child(
            div()
                .text_2xl()
                .font_weight(FontWeight::BOLD)
                .line_height(relative(1.08))
                .child(value),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(note),
        )
}

fn empty_state(
    ui: UiLang,
    zh_title: &'static str,
    es_title: &'static str,
    zh_description: &'static str,
    es_description: &'static str,
) -> Div {
    div().w_full().child(
        Empty::new()
            .header(
                EmptyHeader::new()
                    .title(EmptyTitle::new().child(ui.text(zh_title, es_title)))
                    .description(
                        EmptyDescription::new().child(ui.text(zh_description, es_description)),
                    ),
            )
            .p_4(),
    )
}

fn section_shell(
    app: &AppView,
    cx: &mut Context<AppView>,
    index: usize,
    title: String,
    body: Option<Div>,
) -> Div {
    let open = app.stats.sections[index];
    let marker = if open { "▾" } else { "▸" };
    let toggle = app
        .button(
            format!("stats-section-{index}"),
            format!("{marker} {title}"),
            Action::StatsSection(index as u8),
            cx,
        )
        .small()
        .outline()
        .aria_expanded(open);
    panel(cx)
        .gap_2()
        .child(div().flex().items_center().justify_between().child(toggle))
        .when_some(body, |view, body| {
            view.child(Collapsible::new().open(true).content(body))
        })
}

fn build_daily(rows: &[Row]) -> BTreeMap<String, DailyStat> {
    let mut daily = BTreeMap::new();
    for row in rows {
        let day = text(row, "day");
        if day.is_empty() {
            continue;
        }
        let entry = daily.entry(day).or_insert_with(DailyStat::default);
        entry.listen_seconds += row["listen_seconds"].as_f64().unwrap_or(0.);
        entry.review_count += row["review_count"].as_f64().unwrap_or(0.);
        entry.pomodoro_count += row["pomodoro_count"].as_f64().unwrap_or(0.);
    }
    daily
}

fn speaking_accuracy(record: &Value) -> Option<f64> {
    let value = record["score"]["accuracy"]
        .as_f64()
        .or_else(|| record["accuracy"].as_f64().map(|v| v * 100.))?;
    value.is_finite().then_some(value.clamp(0., 100.))
}

pub(super) fn content(
    app: &AppView,
    viewport_width: f32,
    window: &Window,
    cx: &mut Context<AppView>,
) -> Div {
    let ui = app.ui_lang;
    let compact = viewport_width < 940.;
    let mut content = div().flex().flex_col().gap_5().w_full();
    if app.stats_loading() && !app.stats_loaded() {
        return content
            .child(Skeleton::new().h(px(26.)).w(px(300.)).rounded_md())
            .child(
                div()
                    .flex()
                    .gap_3()
                    .flex_wrap()
                    .children((0..4).map(|_| Skeleton::new().h(px(92.)).w(px(170.)).rounded_xl())),
            )
            .child(Skeleton::new().w_full().h(px(300.)).rounded_xl());
    }
    let error = app.stats_error().to_string();
    if !error.is_empty() && !app.stats_loaded() {
        return content.child(
            panel(cx)
                .text_color(cx.theme().danger)
                .child(format!(
                    "{} {}",
                    ui.text(
                        "读取统计数据失败：",
                        "No se pudieron leer las estadísticas: "
                    ),
                    error
                ))
                .child(
                    app.button(
                        "stats-retry",
                        ui.text("重新读取", "Reintentar"),
                        Action::Refresh,
                        cx,
                    )
                    .small()
                    .outline(),
                ),
        );
    }

    let rows = &app.data.stats;
    let daily = build_daily(rows);
    let range = app.stats.range;
    let today = clarora_gpui::data::current_study_date();
    let range_days = match range {
        0 => 1,
        1 => 7,
        2 => 14,
        _ => 0,
    };
    let range_start = (range != 3).then(|| today - chrono::Duration::days(range_days - 1));
    let in_range = |day: &str| {
        range_start.is_none_or(|start| {
            chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
                .is_ok_and(|date| date >= start && date <= today)
        })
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
    let listening_seconds: f64 = daily
        .iter()
        .filter(|(day, _)| in_range(day))
        .map(|(_, stat)| stat.listen_seconds)
        .sum();
    let review: f64 = daily
        .iter()
        .filter(|(day, _)| in_range(day))
        .map(|(_, stat)| stat.review_count)
        .sum();
    let pomodoro: f64 = daily
        .iter()
        .filter(|(day, _)| in_range(day))
        .map(|(_, stat)| stat.pomodoro_count)
        .sum();
    let browser_daily = app.browser_usage.daily();
    let browser_enabled = app.browser_usage.enabled();
    let browser_seconds = browser_daily
        .iter()
        .filter_map(|(day, seconds)| in_range(day).then_some(*seconds))
        .fold(0u64, u64::saturating_add);
    let browser_note = if browser_enabled {
        ui.text(
            "Chrome 前台活跃 · 仅本机",
            "Chrome en primer plano · Solo local",
        )
    } else {
        ui.text("记录已暂停 · 仅本机", "Registro en pausa · Solo local")
    };
    let range_label = match range {
        0 => ui.text("今日", "Hoy"),
        1 => ui.text("近 7 天", "Últimos 7 días"),
        2 => ui.text("近 14 天", "Últimos 14 días"),
        _ => ui.text("全部", "Todo"),
    };
    let average_note = if focus_distractions == 0 {
        if focus_minutes > 0. {
            ui.text(
                "0 次分心 · 平均间隔 —",
                "0 distracciones · intervalo medio —",
            )
            .to_string()
        } else {
            ui.text("暂无已结束专注", "Sin sesiones finalizadas")
                .to_string()
        }
    } else {
        match ui {
            UiLang::Zh => format!(
                "平均间隔 {} · {} 次分心",
                format_minutes(ui, focus_minutes / focus_distractions as f64),
                focus_distractions
            ),
            UiLang::Es => format!(
                "Intervalo medio {} · {} distracciones",
                format_minutes(ui, focus_minutes / focus_distractions as f64),
                focus_distractions
            ),
        }
    };

    let range_buttons = ButtonGroup::new("stats-range-group")
        .small()
        .outline()
        .children(
            [
                (0u8, "stats-range-0", t(ui, "今日", "Hoy")),
                (1, "stats-range-1", t(ui, "近 7 天", "Últimos 7 días")),
                (2, "stats-range-2", t(ui, "近 14 天", "Últimos 14 días")),
                (3, "stats-range-3", t(ui, "全部", "Todo")),
            ]
            .into_iter()
            .map(|(value, id, label)| {
                app.button(id, label, Action::StatsRange(value), cx)
                    .selected(range == value)
            }),
        );
    content = content.child(
        div()
            .flex()
            .flex_col()
            .gap_3()
            .when(compact, |v| v.items_start())
            .when(!compact, |v| v)
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{} · {}",
                        ui.text("学习概览", "Resumen"),
                        range_span(ui, range, today)
                    )),
            )
            .child(range_buttons),
    );
    content = content.child(
        div().flex().gap_3().flex_wrap().children([
            metric_card(
                cx,
                format!(
                    "{} · {}",
                    range_label,
                    ui.text("已结束专注", "Enfoque finalizado")
                ),
                format_minutes(ui, focus_minutes),
                average_note,
            ),
            metric_card(
                cx,
                format!("{} · {}", range_label, ui.text("媒体播放", "Reproducción")),
                format_minutes(ui, listening_seconds / 60.),
                ui.text("未暂停的音视频播放", "Audio/vídeo sin pausa")
                    .to_string(),
            ),
            metric_card(
                cx,
                format!("{} · {}", range_label, ui.text("复习卡片", "Repasos")),
                format!("{:.0}", review + 0.0),
                ui.text("张卡片", "tarjetas").to_string(),
            ),
            metric_card(
                cx,
                format!("{} · {}", range_label, ui.text("完成番茄钟", "Pomodoros")),
                format!("{:.0}", pomodoro + 0.0),
                ui.text("轮", "sesiones").to_string(),
            ),
            metric_card(
                cx,
                format!(
                    "{} · {}",
                    range_label,
                    ui.text("Chrome 使用", "Uso de Chrome")
                ),
                format_minutes(ui, browser_seconds as f64 / 60.),
                browser_note.to_string(),
            )
            .relative()
            .children(calendar_probe_child("stats-browser-usage-card")),
        ]),
    );
    let browser_has_data = browser_daily.values().any(|seconds| *seconds > 0);
    let browser_muted = cx.theme().muted_foreground;
    let browser_panel = div()
        .relative()
        .flex()
        .flex_col()
        .gap_1p5()
        .px_3()
        .py_2()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().muted.opacity(0.18))
        .children(calendar_probe_child("stats-browser-usage-controls"))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .flex_1()
                        .min_w(px(260.))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(ui.text("Chrome 使用时长", "Tiempo de uso de Chrome")),
                        )
                        .child(div().text_xs().text_color(browser_muted).child(ui.text(
                            "仅统计 Chrome 前台且最近 60 秒内有键鼠活动的时间。每日秒数只保存在本机，不记录网址或页面内容，也不参与云同步和匿名统计。",
                            "Solo cuenta el tiempo con Chrome en primer plano y actividad de teclado o ratón en los últimos 60 s. Los segundos diarios se guardan solo en este equipo; no se registran URL ni contenido de páginas, ni se envían a la nube o a las estadísticas anónimas.",
                        ))),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .relative()
                                .children(calendar_probe_child("stats-browser-usage-switch"))
                                .child(
                                    Switch::new("browser-usage-enabled")
                                        .label(ui.text(
                                            "记录 Chrome 使用时长",
                                            "Registrar uso de Chrome",
                                        ))
                                        .checked(browser_enabled)
                                        .on_click(cx.listener(|this, checked: &bool, window, cx| {
                                            this.handle(Action::BrowserUsageEnabled(*checked), window, cx);
                                        })),
                                ),
                        )
                        .when(browser_has_data, |row| {
                            row.child(
                                div()
                                    .relative()
                                    .children(calendar_probe_child("stats-browser-usage-clear"))
                                    .child(
                                        app.button(
                                            "browser-usage-clear",
                                            ui.text("清除记录", "Borrar registros"),
                                            Action::BrowserUsageClear,
                                            cx,
                                        )
                                        .small()
                                        .outline(),
                                    ),
                            )
                        }),
                ),
        )
        .when(!browser_enabled, |view| {
            view.child(div().text_xs().text_color(browser_muted).child(ui.text(
                "记录已暂停，已保存的历史不会被删除。",
                "El registro está en pausa; los datos guardados se conservan.",
            )))
        });
    let total_records = daily
        .values()
        .map(|s| s.review_count + s.listen_seconds + s.pomodoro_count)
        .sum::<f64>();
    if total_records <= 0.
        && app.data.focus_by_day.is_empty()
        && app.data.focus_sessions.is_empty()
        && app.data.speaking.is_empty()
        && app.data.audio_stats.is_empty()
        && !browser_has_data
    {
        content = content.child(empty_state(
            ui,
            "还没有学习记录",
            "Aún no hay registros",
            "完成一次专注、播放、复习或跟读后，这里会出现统计。",
            "Las estadísticas aparecerán tras una sesión de enfoque, reproducción, repaso o lectura.",
        ));
    }
    let selected_day = if app.stats.day.is_empty() {
        clarora_gpui::data::current_study_day()
    } else {
        app.stats.day.clone()
    };
    let selected_date =
        chrono::NaiveDate::parse_from_str(&selected_day, "%Y-%m-%d").unwrap_or(today);
    let last14 = (0..14)
        .rev()
        .map(|offset| {
            let date = today - chrono::Duration::days(offset);
            let key = date.format("%Y-%m-%d").to_string();
            (key, date)
        })
        .collect::<Vec<_>>();
    let focus_days = last14
        .iter()
        .map(|(key, _)| {
            (
                key.clone(),
                app.data.focus_by_day.get(key).copied().unwrap_or(0.),
            )
        })
        .collect::<Vec<_>>();
    let media_days = last14
        .iter()
        .map(|(key, _)| {
            (
                key.clone(),
                daily.get(key).map(|stat| stat.listen_seconds).unwrap_or(0.) / 60.,
            )
        })
        .collect::<Vec<_>>();
    let review_days = last14
        .iter()
        .map(|(day, _)| {
            (
                day.clone(),
                daily.get(day).map_or(0., |stat| stat.review_count),
            )
        })
        .collect::<Vec<_>>();
    let browser_days = last14
        .iter()
        .map(|(day, _)| {
            (
                day.clone(),
                browser_daily.get(day).copied().unwrap_or(0) as f64 / 60.,
            )
        })
        .collect::<Vec<_>>();
    let metrics = [
        ("focus", ui.text("专注", "Enfoque"), focus_days),
        ("media", ui.text("媒体播放", "Reproducción"), media_days),
        ("review", ui.text("复习卡片", "Repasos"), review_days),
        ("browser", "Chrome", browser_days),
    ];
    let (key, label, days) = &metrics[usize::from(app.stats.trend)];
    let max = days.iter().map(|(_, v)| *v).fold(1., f64::max);
    content = content.child(
        div()
            .flex()
            .flex_col()
            .gap_2()
            .border_t_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .py_3()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(ui.text("近 14 天趋势", "Tendencia de 14 días")),
                    )
                    .child(div().flex().items_center().flex_wrap().gap_1().children(
                        metrics.iter().enumerate().map(|(i, (_, label, _))| {
                            app.button(
                                format!("stats-trend-option-{i}"),
                                *label,
                                Action::StatsTrend(i as u8),
                                cx,
                            )
                            .ghost()
                            .selected(app.stats.trend == i as u8)
                        }),
                    )),
            )
            .child(shared_trend_chart(
                ui,
                cx,
                key,
                label,
                days,
                max,
                &selected_day,
            )),
    );
    content = content.child(focus_calendar_panel(
        app,
        today,
        &selected_day,
        ui,
        compact,
        window,
        cx,
    ));
    content = content.child(browser_panel);

    let heatmap_open = app.stats.sections[0];
    let heatmap_body = heatmap_open.then(|| {
        let mut body = div().flex().flex_col().gap_2();
        let start =
            today - chrono::Duration::days(today.weekday().num_days_from_monday() as i64 + 16 * 7);
        let theme = cx.theme().clone();
        let mut rows_div = div().flex().flex_col().gap_1();
        for row in 0usize..7 {
            let mut row_div = div().flex().items_center().gap_1();
            let label_date = start + chrono::Duration::days(row as i64);
            row_div = row_div.child(
                div()
                    .w(px(18.))
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(weekday_initial(ui, label_date)),
            );
            for col in 0usize..17 {
                let date = start + chrono::Duration::days(col as i64 * 7 + row as i64);
                if date > today {
                    row_div = row_div.child(div().size(px(18.)).rounded_sm());
                    continue;
                }
                let key = date.format("%Y-%m-%d").to_string();
                let count = daily.get(&key).map(|stat| stat.review_count).unwrap_or(0.);
                let color = if count <= 0. {
                    theme.muted.opacity(0.35)
                } else if count <= 10. {
                    theme.primary.opacity(0.35)
                } else if count <= 30. {
                    theme.primary.opacity(0.65)
                } else {
                    theme.primary
                };
                let tip = format!("{} · {} {:.0}", key, t(ui, "复习", "Repasos"), count);
                row_div = row_div.child(
                    div()
                        .id(("stats-heatmap-cell", row * 17 + col))
                        .size(px(18.))
                        .rounded_sm()
                        .bg(color)
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
                );
            }
            rows_div = rows_div.child(row_div);
        }
        body = body.child(rows_div).child(
            div()
                .flex()
                .gap_3()
                .items_center()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(ui.text("0", "0"))
                .child(
                    div()
                        .size(px(12.))
                        .rounded_sm()
                        .bg(theme.muted.opacity(0.35)),
                )
                .child(ui.text("1–10", "1–10"))
                .child(
                    div()
                        .size(px(12.))
                        .rounded_sm()
                        .bg(theme.primary.opacity(0.35)),
                )
                .child(ui.text("11–30", "11–30"))
                .child(
                    div()
                        .size(px(12.))
                        .rounded_sm()
                        .bg(theme.primary.opacity(0.65)),
                )
                .child(ui.text("31+", "31+"))
                .child(div().size(px(12.)).rounded_sm().bg(theme.primary)),
        );
        body
    });
    content = content.child(section_shell(
        app,
        cx,
        0,
        ui.text(
            "复习习惯 · 最近 17 周",
            "Hábito de repaso · últimas 17 semanas",
        )
        .to_string(),
        heatmap_body,
    ));

    let speaking_open = app.stats.sections[1];
    let speaking_body = speaking_open.then(|| {
        let records = app.data.speaking.iter().rev().collect::<Vec<_>>();
        let mut points = Vec::new();
        let mut labels = Vec::new();
        for (index, record) in records.iter().enumerate() {
            if let Some(value) = speaking_accuracy(record) {
                let label = (index + 1).to_string();
                labels.push((label.clone(), value));
                points.push((label, value));
            }
        }
        if points.is_empty() {
            empty_state(
                ui,
                "暂无已评分跟读记录",
                "Sin lecturas evaluadas",
                "完成跟读评分后会显示准确度趋势和逐次成绩。",
                "La tendencia y las puntuaciones aparecerán tras evaluar una lectura.",
            )
        } else {
            let chart = div().w_full().h(px(170.)).child(
                LineChart::new(points.clone())
                    .id("stats-speaking-line")
                    .x(|(label, _)| label.clone())
                    .y(|(_, value)| *value)
                    .y_domain(0., 100.)
                    .linear()
                    .dot()
                    .appear(false)
                    .grid(true)
                    .x_axis(true)
                    .y_tick_count(4)
                    .x_tick_count(points.len().clamp(2, 6))
                    .y_tick_format(|value| format!("{value:.0}%"))
                    .tooltip_title(|(label, _)| format!("#{label}").into())
                    .tooltip_value(|_, value| format!("{value:.0}%").into())
                    .accessibility_label(
                        ui.text("最近跟读准确度折线图", "Gráfico de precisión reciente"),
                    )
                    .stroke(cx.theme().primary),
            );
            let mut scores = div().flex().flex_wrap().gap_2();
            for (label, value) in labels {
                scores = scores.child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(cx.theme().muted.opacity(0.25))
                        .text_xs()
                        .child(format!("#{label} · {value:.0}%")),
                );
            }
            div().flex().flex_col().gap_2().child(chart).child(scores)
        }
    });
    content = content.child(section_shell(
        app,
        cx,
        1,
        ui.text(
            "跟读准确度 · 最近 20 次",
            "Precisión de lectura · últimas 20 veces",
        )
        .to_string(),
        speaking_body,
    ));

    let audio_open = app.stats.sections[2];
    let audio_body = audio_open.then(|| audio_playback_stats(app, ui, cx));
    content = content.child(section_shell(
        app,
        cx,
        2,
        ui.text(
            "音频播放排行 · 累计 Top 10",
            "Audio más escuchado · Top 10 acumulado",
        )
        .to_string(),
        audio_body,
    ));

    let daily_open = app.stats.sections[3];
    let daily_body = daily_open.then(|| {
        let mut header_cells = vec![
            t(ui, "学习日", "Día"),
            t(ui, "复习", "Repasos"),
            t(ui, "媒体", "Media"),
            t(ui, "专注", "Enfoque"),
            t(ui, "番茄钟", "Pomodoros"),
            t(ui, "Chrome", "Chrome"),
        ]
        .into_iter()
        .map(|label| TableHead::new().child(label.to_string()))
        .collect::<Vec<_>>();
        let mut header = TableRow::new();
        for cell in header_cells.drain(..) {
            header = header.child(cell);
        }
        let mut body_rows = Vec::new();
        for (key, date) in last14.iter().rev() {
            let stat = daily.get(key).copied().unwrap_or_default();
            let focus = app.data.focus_by_day.get(key).copied().unwrap_or(0.);
            body_rows.push(
                TableRow::new()
                    .id(format!("stats-daily-row-{key}"))
                    .child(
                        TableCell::new().child(
                            app.button(
                                format!("stats-daily-day-{key}"),
                                format!("{} {}", key, weekday_label(ui, *date)),
                                Action::StatsDay(key.clone()),
                                cx,
                            )
                            .small()
                            .outline()
                            .selected(key == &selected_day),
                        ),
                    )
                    .child(
                        TableCell::new()
                            .text_right()
                            .child(format!("{:.0}", stat.review_count)),
                    )
                    .child(
                        TableCell::new()
                            .text_right()
                            .child(format_minutes_compact(ui, stat.listen_seconds / 60.)),
                    )
                    .child(
                        TableCell::new()
                            .text_right()
                            .child(format_minutes_compact(ui, focus)),
                    )
                    .child(
                        TableCell::new()
                            .text_right()
                            .child(format!("{:.0}", stat.pomodoro_count)),
                    )
                    .child(TableCell::new().text_right().child(format_minutes_compact(
                        ui,
                        browser_daily.get(key).copied().unwrap_or(0) as f64 / 60.,
                    ))),
            );
        }
        div().w_full().child(
            div()
                .id("stats-daily-table-scroll")
                .w_full()
                .overflow_x_scroll()
                .child(
                    Table::new()
                        .id("stats-daily-table")
                        .small()
                        .accessibility_label(
                            ui.text("最近 14 个学习日明细", "Detalle de los últimos 14 días"),
                        )
                        .child(TableHeader::new().child(header))
                        .child(TableBody::new().children(body_rows)),
                ),
        )
    });
    content = content.child(section_shell(
        app,
        cx,
        3,
        ui.text(
            "每日明细 · 最近 14 个学习日",
            "Detalle diario · últimos 14 días",
        )
        .to_string(),
        daily_body,
    ));

    content = content.child(
        LiveRegion::new(
            "stats-live-region",
            format!("{} · {}", selected_day, weekday_label(ui, selected_date)),
        )
        .absolute()
        .top_0()
        .left_0()
        .size_0()
        .overflow_hidden(),
    );
    content
}

#[cfg(feature = "probes")]
pub(super) fn browser_usage_probe_self_check() -> anyhow::Result<()> {
    anyhow::ensure!(
        format_minutes(UiLang::Zh, 25.) == "25 分钟"
            && format_minutes(UiLang::Es, 25.) == "25 min"
            && format_minutes_compact(UiLang::Zh, 0.) == "0"
            && format_minutes_compact(UiLang::Zh, 0.5) == "<1 分"
            && format_minutes_compact(UiLang::Es, 90.) == "1.5 h",
        "browser usage duration formatting drifted"
    );
    Ok(())
}

fn shared_trend_chart(
    ui: UiLang,
    cx: &mut Context<AppView>,
    key: &'static str,
    title: &'static str,
    days: &[(String, f64)],
    shared_max: f64,
    selected_day: &str,
) -> Div {
    let theme = cx.theme().clone();
    let mut bars = div().flex().items_end().gap_1().h(px(112.));
    for (day, minutes) in days {
        let selected = day == selected_day;
        let height = if *minutes > 0. {
            (minutes / shared_max * 96.).max(2.) as f32
        } else {
            0.
        };
        let date = day.get(5..).unwrap_or(day).to_string();
        let day_value = *minutes;
        let value = if key == "review" {
            format!("{day_value:.0} {}", t(ui, "张", "tarjetas"))
        } else {
            format_minutes(ui, day_value)
        };
        let tip = format!("{day} · {title} · {value}");
        let day_action = day.clone();
        let day_id = format!("stats-trend-{key}-{day}");
        bars = bars.child(
            div()
                .flex_1()
                .min_w(px(22.))
                .h_full()
                .flex()
                .flex_col()
                .justify_end()
                .items_center()
                .gap_1()
                .px(px(2.))
                .rounded_md()
                .when(selected, |v| {
                    v.bg(theme.primary.opacity(0.12))
                        .border_1()
                        .border_color(theme.primary)
                })
                .hover(|v| v.bg(theme.muted.opacity(0.3)))
                .cursor_pointer()
                .id(day_id)
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.handle(Action::StatsDay(day_action.clone()), window, cx);
                }))
                .child(
                    div()
                        .text_xs()
                        .text_color(if selected {
                            theme.primary
                        } else {
                            theme.muted_foreground
                        })
                        .child(if *minutes > 0. {
                            format!("{:.0}", minutes)
                        } else {
                            "0".into()
                        }),
                )
                .child(
                    div()
                        .w(px(16.))
                        .h(px(height))
                        .rounded_t_sm()
                        .bg(if selected {
                            theme.primary
                        } else {
                            theme.primary.opacity(0.8)
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(if selected {
                            theme.primary
                        } else {
                            theme.muted_foreground
                        })
                        .child(date),
                ),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(
            div()
                .id("stats-trend-scroll")
                .min_w_0()
                .overflow_x_scroll()
                .child(bars.min_w(px(360.))),
        )
}

/// One date × two-hour time-slot cell is a horizontal golden rectangle:
/// width / (2 × hour height) = 1.618… so the calendar reads as a calm
/// week-planner grid whose data blocks stay narrow and scannable.
const GOLDEN_RATIO: f32 = (1. + 2.236_068) / 2.;
const CALENDAR_AXIS_WIDTH: f32 = 56.;
const CALENDAR_AXIS_GAP: f32 = 8.;
const CALENDAR_HOUR_HEIGHT: f32 = 20.;
const CALENDAR_DAY_WIDTH: f32 = 2. * CALENDAR_HOUR_HEIGHT * GOLDEN_RATIO;
const CALENDAR_BLOCK_INSET: f32 = 3.;
const CALENDAR_HEADER_HEIGHT: f32 = 44.;
const CALENDAR_BOTTOM_LABEL: f32 = 18.;
const CALENDAR_BODY_HEIGHT: f32 = 24. * CALENDAR_HOUR_HEIGHT;

#[cfg(feature = "probes")]
fn calendar_probe_child(key: impl Into<String>) -> Option<AnyElement> {
    crate::probes::ui_smoke_probe::calendar_probe_marker(&key.into())
}

#[cfg(not(feature = "probes"))]
fn calendar_probe_child(_key: impl Into<String>) -> Option<AnyElement> {
    None
}

fn calendar_duration(ui: UiLang, ms: u64) -> String {
    if ms == 0 {
        return match ui {
            UiLang::Zh => "0 秒".into(),
            UiLang::Es => "0 s".into(),
        };
    }
    if ms < 60_000 {
        let seconds = ms.div_ceil(1000);
        return match ui {
            UiLang::Zh => format!("{seconds} 秒"),
            UiLang::Es => format!("{seconds} s"),
        };
    }
    let minutes = ms as f64 / 60_000.;
    if minutes >= 59.95 {
        let total = minutes.round() as u64;
        let hours = total / 60;
        let mins = total % 60;
        return match ui {
            UiLang::Zh if mins == 0 => format!("{hours} 小时"),
            UiLang::Zh => format!("{hours} 小时 {mins} 分"),
            UiLang::Es if mins == 0 => format!("{hours} h"),
            UiLang::Es => format!("{hours} h {mins} min"),
        };
    }
    let rounded = (minutes - minutes.round()).abs() < 0.05;
    match ui {
        UiLang::Zh if rounded => format!("{minutes:.0} 分钟"),
        UiLang::Zh => format!("{minutes:.1} 分钟"),
        UiLang::Es if rounded => format!("{minutes:.0} min"),
        UiLang::Es => format!("{:.1} min", minutes).replace('.', ","),
    }
}

fn calendar_full_date(ui: UiLang, date: &str, naive: chrono::NaiveDate) -> String {
    match ui {
        UiLang::Zh => date.to_string(),
        UiLang::Es => naive.format("%d/%m/%Y").to_string(),
    }
}

fn calendar_hour_status(ui: UiLang, view: &clarora_gpui::focus_periods::FocusHour) -> String {
    if view.duration_ms == 0 {
        return t(
            ui,
            "本地时钟跳过了这一时段",
            "Esta franja no existe por el cambio de hora",
        )
        .to_owned();
    }
    if view.elapsed_ms == 0 {
        return t(ui, "尚未到达", "Franja futura").to_owned();
    }
    let partial = if view.elapsed_ms < view.duration_ms {
        t(ui, "截至现在 · ", "Hasta ahora · ")
    } else {
        ""
    };
    match ui {
        UiLang::Zh => format!(
            "{partial}专注 {} · 未记录 {}",
            calendar_duration(ui, view.focus_ms),
            calendar_duration(ui, view.elapsed_ms.saturating_sub(view.focus_ms)),
        ),
        UiLang::Es => format!(
            "{partial}Enfoque {} · Sin registrar {}",
            calendar_duration(ui, view.focus_ms),
            calendar_duration(ui, view.elapsed_ms.saturating_sub(view.focus_ms)),
        ),
    }
}

fn calendar_hour_tooltip(
    ui: UiLang,
    date_text: &str,
    hour_index: usize,
    view: &clarora_gpui::focus_periods::FocusHour,
) -> String {
    format!(
        "{date_text} · {} · {}",
        calendar_hour_range(ui, hour_index),
        calendar_hour_status(ui, view)
    )
}

fn calendar_block_tooltip(ui: UiLang, range: &str, duration_ms: u64, ongoing: bool) -> String {
    let duration = calendar_duration(ui, duration_ms);
    let ongoing = if ongoing {
        ui.text(" · 进行中", " · En curso")
    } else {
        ""
    };
    match ui {
        UiLang::Zh => format!("连续专注 · {range} · {duration}{ongoing}"),
        UiLang::Es => format!("Enfoque continuo · {range} · {duration}{ongoing}"),
    }
}

fn calendar_legacy_tooltip(ui: UiLang, ended_text: &str, actual_ms: u64) -> String {
    format!(
        "{} · {ended_text} · {}",
        ui.text("旧记录", "Registro antiguo"),
        calendar_duration(ui, actual_ms)
    )
}

fn calendar_local_time(ms: u64) -> Option<chrono::DateTime<chrono::Local>> {
    chrono::DateTime::from_timestamp_millis(i64::try_from(ms).ok()?)
        .map(|time| time.with_timezone(&chrono::Local))
}

fn calendar_wall_start(day: &str) -> Option<chrono::NaiveDateTime> {
    chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .ok()?
        .and_hms_opt(4, 0, 0)
}

fn calendar_wall_minutes(ms: u64, day: &str) -> Option<f64> {
    let start = calendar_wall_start(day)?;
    let local = calendar_local_time(ms)?.naive_local();
    Some((local - start).num_milliseconds() as f64 / 60_000.)
}

fn calendar_wall_fraction(ms: u64, day: &str) -> f32 {
    calendar_wall_minutes(ms, day)
        .map(|minutes| (minutes / 1440.) as f32)
        .unwrap_or(0.)
        .clamp(0., 1.)
}

fn calendar_local_offset_seconds(ms: u64) -> Option<i32> {
    Some(calendar_local_time(ms)?.offset().fix().local_minus_utc())
}

fn calendar_wall_minutes_of_local(
    local: chrono::NaiveDateTime,
    day_wall_start: chrono::NaiveDateTime,
) -> f64 {
    (local - day_wall_start).num_milliseconds() as f64 / 60_000.
}

/// Repeated wall-clock window on a fall-back day:
/// `(start_minutes, end_minutes, first_occurrence_offset, second_occurrence_offset)`.
fn calendar_repeated_window(day: &str) -> Option<(f64, f64, i32, i32)> {
    let day_wall_start = calendar_wall_start(day)?;
    let (day_start, day_end) = clarora_gpui::focus_periods::day_bounds(day)?;
    if day_end <= day_start + 1 {
        return None;
    }
    let start_offset = calendar_local_offset_seconds(day_start)?;
    let end_offset = calendar_local_offset_seconds(day_end - 1)?;
    if end_offset >= start_offset {
        return None;
    }
    let (mut lo, mut hi) = (day_start, day_end - 1);
    while hi - lo > 1 {
        let middle = lo + (hi - lo) / 2;
        if calendar_local_offset_seconds(middle)? == start_offset {
            lo = middle;
        } else {
            hi = middle;
        }
    }
    let before = calendar_local_offset_seconds(hi - 1)?;
    let after = calendar_local_offset_seconds(hi)?;
    if after >= before {
        return None;
    }
    let after_wall =
        calendar_wall_minutes_of_local(calendar_local_time(hi)?.naive_local(), day_wall_start);
    let repeated_minutes = f64::from(before - after) / 60.;
    Some((after_wall, after_wall + repeated_minutes, before, after))
}

fn calendar_push_piece(
    pieces: &mut Vec<(f32, f32, Option<u8>)>,
    start: f64,
    end: f64,
    lane: Option<u8>,
) {
    if end > start {
        pieces.push(((start / 1440.) as f32, (end / 1440.) as f32, lane));
    }
}

/// Project an actual interval onto the fixed 24-hour wall-clock axis used by
/// the grid. Split only at UTC offset changes; ordinary multi-hour blocks stay
/// one continuous piece. On a fall-back day, first and second occurrences of
/// the repeated hour receive separate half-lanes.
fn calendar_wall_pieces(start_ms: u64, end_ms: u64, day: &str) -> Vec<(f32, f32, Option<u8>)> {
    let Some(day_wall_start) = calendar_wall_start(day) else {
        return Vec::new();
    };
    if end_ms <= start_ms {
        return Vec::new();
    }
    let repeated = calendar_repeated_window(day);
    let mut raw: Vec<(f64, f64, i32)> = Vec::new();
    let mut at = start_ms;
    while at < end_ms {
        let Some(local) = calendar_local_time(at) else {
            break;
        };
        let offset = local.offset().fix().local_minus_utc();
        let mut limit = end_ms;
        if calendar_local_offset_seconds(end_ms - 1) != Some(offset) {
            let (mut lo, mut hi) = (at, end_ms - 1);
            while hi - lo > 1 {
                let middle = lo + (hi - lo) / 2;
                if calendar_local_offset_seconds(middle) == Some(offset) {
                    lo = middle;
                } else {
                    hi = middle;
                }
            }
            limit = hi;
        }
        let wall_start = calendar_wall_minutes_of_local(local.naive_local(), day_wall_start);
        let wall_end = wall_start + (limit - at) as f64 / 60_000.;
        if wall_end > wall_start && wall_end > 0. && wall_start < 1440. {
            raw.push((wall_start.max(0.), wall_end.min(1440.), offset));
        }
        if limit <= at {
            break;
        }
        at = limit;
    }
    let mut pieces = Vec::new();
    for (wall_start, wall_end, offset) in raw {
        if let Some((window_start, window_end, first, second)) = repeated {
            let inside_start = wall_start.max(window_start);
            let inside_end = wall_end.min(window_end);
            if inside_start >= inside_end {
                calendar_push_piece(&mut pieces, wall_start, wall_end, None);
            } else {
                calendar_push_piece(&mut pieces, wall_start, inside_start, None);
                let lane = if offset == first {
                    0
                } else if offset == second {
                    1
                } else {
                    0
                };
                calendar_push_piece(&mut pieces, inside_start, inside_end, Some(lane));
                calendar_push_piece(&mut pieces, inside_end, wall_end, None);
            }
        } else {
            calendar_push_piece(&mut pieces, wall_start, wall_end, None);
        }
    }
    pieces
}

fn calendar_reveal_offset(viewport_width: f32, days: u8, column: usize, current: f32) -> f32 {
    let grid_width = f32::from(days) * CALENDAR_DAY_WIDTH;
    let max_offset = (grid_width - viewport_width).max(0.);
    let left = column as f32 * CALENDAR_DAY_WIDTH;
    let right = left + CALENDAR_DAY_WIDTH;
    let desired = if left < current {
        left
    } else if right > current + viewport_width {
        right - viewport_width
    } else {
        current
    };
    desired.clamp(0., max_offset)
}

#[cfg(feature = "probes")]
pub(super) fn calendar_probe_day_width() -> f32 {
    CALENDAR_DAY_WIDTH
}

#[cfg(feature = "probes")]
pub(super) fn calendar_probe_block_width() -> f32 {
    CALENDAR_DAY_WIDTH - 2. * CALENDAR_BLOCK_INSET
}

#[cfg(feature = "probes")]
pub(super) fn calendar_probe_self_check() -> anyhow::Result<()> {
    anyhow::ensure!(
        calendar_duration(UiLang::Zh, 0) == "0 秒" && calendar_duration(UiLang::Es, 0) == "0 s",
        "zero focus duration did not render as zero"
    );
    anyhow::ensure!(
        calendar_duration(UiLang::Zh, 3_598_980) == "1 小时",
        "59.983 minutes did not roll into one hour"
    );
    let date = chrono::NaiveDate::from_ymd_opt(2026, 12, 17).expect("valid probe date");
    anyhow::ensure!(
        calendar_full_date(UiLang::Zh, "2026-12-17", date) == "2026-12-17"
            && calendar_full_date(UiLang::Es, "2026-12-17", date) == "17/12/2026",
        "calendar full-date localization mismatch"
    );
    anyhow::ensure!(
        (CALENDAR_DAY_WIDTH / (2. * CALENDAR_HOUR_HEIGHT) - GOLDEN_RATIO).abs() < 1e-5
            && (CALENDAR_DAY_WIDTH - 64.72136).abs() < 0.01,
        "calendar golden geometry constants drifted"
    );
    if let Some((start, end)) = clarora_gpui::focus_periods::day_bounds("2026-12-17") {
        anyhow::ensure!(
            calendar_wall_fraction(start, "2026-12-17").abs() < 0.001
                && (calendar_wall_fraction(end, "2026-12-17") - 1.).abs() < 0.001,
            "calendar wall projection did not map study-day bounds to 0..1"
        );
        let pieces = calendar_wall_pieces(start + 3_600_000, start + 7_200_000, "2026-12-17");
        anyhow::ensure!(
            !pieces.is_empty() && pieces.iter().all(|(top, bottom, _)| bottom > top),
            "calendar wall pieces were empty or inverted"
        );
        let long_pieces =
            calendar_wall_pieces(start + 2 * 3_600_000, start + 5 * 3_600_000, "2026-12-17");
        anyhow::ensure!(
            long_pieces.len() == 1 && long_pieces[0].2.is_none(),
            "multi-hour continuous block was split into multiple wall pieces"
        );
    }
    let target = calendar_reveal_offset(319., 7, 6, 0.);
    anyhow::ensure!(
        (target - (7. * CALENDAR_DAY_WIDTH - 319.)).abs() < 0.01,
        "calendar reveal offset for the newest column drifted: {target}"
    );
    let zh_day = calendar_day_tooltip(UiLang::Zh, "2026-12-17", date, true, true);
    let es_day = calendar_day_tooltip(UiLang::Es, "2026-12-17", date, true, true);
    anyhow::ensure!(
        zh_day == "2026-12-17 · 周四 · 今天 · 含旧记录"
            && es_day == "17/12/2026 · jue · Hoy · Incluye registros antiguos",
        "calendar day tooltip localization mismatch: {zh_day} / {es_day}"
    );
    anyhow::ensure!(
        calendar_hour_range(UiLang::Zh, 19) == "23:00–次日 00:00"
            && calendar_hour_range(UiLang::Es, 19) == "23:00–00:00 del día siguiente",
        "cross-midnight hour range localization mismatch"
    );
    let skipped = clarora_gpui::focus_periods::FocusHour::default();
    let future = clarora_gpui::focus_periods::FocusHour {
        duration_ms: 3_600_000,
        elapsed_ms: 0,
        focus_ms: 0,
        ..Default::default()
    };
    let partial = clarora_gpui::focus_periods::FocusHour {
        duration_ms: 3_600_000,
        elapsed_ms: 1_800_000,
        focus_ms: 600_000,
        ..Default::default()
    };
    anyhow::ensure!(
        calendar_hour_status(UiLang::Zh, &skipped) == "本地时钟跳过了这一时段"
            && calendar_hour_status(UiLang::Es, &future) == "Franja futura"
            && calendar_hour_status(UiLang::Es, &partial)
                == "Hasta ahora · Enfoque 10 min · Sin registrar 20 min"
            && calendar_hour_tooltip(UiLang::Zh, "2026-12-17", 19, &future)
                == "2026-12-17 · 23:00–次日 00:00 · 尚未到达",
        "calendar hour tooltip/status localization mismatch"
    );
    anyhow::ensure!(
        calendar_block_tooltip(UiLang::Zh, "08:00–10:30", 9_000_000, true)
            == "连续专注 · 08:00–10:30 · 2 小时 30 分 · 进行中"
            && calendar_block_tooltip(UiLang::Es, "08:00–10:30", 9_000_000, false)
                == "Enfoque continuo · 08:00–10:30 · 2 h 30 min"
            && calendar_legacy_tooltip(UiLang::Zh, "14:00", 720_000) == "旧记录 · 14:00 · 12 分钟"
            && calendar_legacy_tooltip(UiLang::Es, "14:00", 720_000)
                == "Registro antiguo · 14:00 · 12 min",
        "calendar block/legacy tooltip localization mismatch"
    );
    Ok(())
}

fn calendar_display_time(ui: UiLang, ms: u64, study_day: &str) -> String {
    let Ok(ms) = i64::try_from(ms) else {
        return "--:--".into();
    };
    let Some(time) = chrono::DateTime::from_timestamp_millis(ms) else {
        return "--:--".into();
    };
    let local = time.with_timezone(&chrono::Local);
    let clock = local.format("%H:%M").to_string();
    let study_date = chrono::NaiveDate::parse_from_str(study_day, "%Y-%m-%d").ok();
    if study_date.is_some_and(|date| local.date_naive() > date) {
        match ui {
            UiLang::Zh => format!("次日 {clock}"),
            UiLang::Es => format!("{clock} del día siguiente"),
        }
    } else {
        clock
    }
}

fn calendar_hour_range(ui: UiLang, hour_index: usize) -> String {
    let start = (hour_index + 4) % 24;
    let end = (start + 1) % 24;
    let start_next = hour_index >= 20;
    let end_next = hour_index >= 19;
    match ui {
        UiLang::Zh if start_next => format!("次日 {start:02}:00–{end:02}:00"),
        UiLang::Zh if end_next => format!("{start:02}:00–次日 {end:02}:00"),
        UiLang::Zh => format!("{start:02}:00–{end:02}:00"),
        UiLang::Es if start_next || end_next => {
            format!("{start:02}:00–{end:02}:00 del día siguiente")
        }
        UiLang::Es => format!("{start:02}:00–{end:02}:00"),
    }
}

fn calendar_date_label(ui: UiLang, date: chrono::NaiveDate) -> String {
    match ui {
        UiLang::Zh => date.format("%m/%d").to_string(),
        UiLang::Es => date.format("%d/%m").to_string(),
    }
}

fn calendar_day_tooltip(
    ui: UiLang,
    date: &str,
    naive: chrono::NaiveDate,
    is_today: bool,
    has_legacy: bool,
) -> String {
    let formatted = calendar_full_date(ui, date, naive);
    let mut parts = vec![formatted, weekday_label(ui, naive).to_string()];
    if is_today {
        parts.push(ui.text("今天", "Hoy").to_string());
    }
    if has_legacy {
        parts.push(
            ui.text("含旧记录", "Incluye registros antiguos")
                .to_string(),
        );
    }
    parts.join(" · ")
}

fn focus_calendar_panel(
    app: &AppView,
    today: chrono::NaiveDate,
    selected_day: &str,
    ui: UiLang,
    compact: bool,
    window: &Window,
    cx: &mut Context<AppView>,
) -> Div {
    use clarora_gpui::focus_periods::{
        clip_to_day, continuous_focus_blocks, hourly_focus, legacy_rounds_for_day, parse,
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
    let body_height = CALENDAR_BODY_HEIGHT;
    let today_label = today.format("%Y-%m-%d").to_string();
    let selected_date =
        chrono::NaiveDate::parse_from_str(selected_day, "%Y-%m-%d").unwrap_or(today);
    let previous = (selected_date - chrono::Duration::days(1))
        .format("%Y-%m-%d")
        .to_string();
    let next = (selected_date + chrono::Duration::days(1))
        .format("%Y-%m-%d")
        .to_string();
    let is_today = selected_day == today_label;
    let selected_column = dates.iter().position(|(date, _)| date == selected_day);
    let selected_in_range = selected_column.is_some();
    let default_keyboard_col = selected_column.unwrap_or_else(|| dates.len().saturating_sub(1));
    let calendar_keyboard = app
        .stats
        .calendar_keyboard
        .map(|(column, row)| (column.min(dates.len().saturating_sub(1)), row.min(24)))
        .unwrap_or((default_keyboard_col, 0));
    let calendar_focused = app
        .stats
        .calendar_focus
        .as_ref()
        .is_some_and(|focus| focus.is_focused(window));
    let reveal_column = if calendar_focused {
        Some(calendar_keyboard.0)
    } else {
        selected_column
    };
    let scroll_handle = &app.stats.calendar_scroll;
    let measured_width = f32::from(scroll_handle.bounds().size.width);
    let viewport_width = if measured_width > 1. {
        measured_width
    } else {
        // Page p_8 (56px total) + panel p_5 (35px total) + 2px borders, then
        // remove this card's fixed time axis and gap. Matches measured layout.
        let content_width = f32::from(window.viewport_size().width)
            - if app.navigation_open { 224. } else { 0. }
            - if app.assistant_embedded {
                app.assistant_width
            } else {
                0.
            }
            - 93.;
        (content_width - CALENDAR_AXIS_WIDTH - CALENDAR_AXIS_GAP).max(CALENDAR_DAY_WIDTH)
    };
    let reveal_signature = format!(
        "{days}:{:?}:{selected_day}:{viewport_width:.1}",
        reveal_column
    );
    let (reveal_changed, first_reveal) = {
        let mut key = app.stats.calendar_reveal_key.borrow_mut();
        let first = key.is_empty();
        if *key != reveal_signature {
            *key = reveal_signature;
            (true, first)
        } else {
            (false, false)
        }
    };
    if reveal_changed {
        let current = -f32::from(scroll_handle.offset().x);
        let target = if let Some(column) = reveal_column {
            calendar_reveal_offset(viewport_width, days, column, current)
        } else if first_reveal {
            (f32::from(days) * CALENDAR_DAY_WIDTH - viewport_width).max(0.)
        } else {
            current
        };
        scroll_handle.set_offset(point(px(-target), px(0.)));
    }

    let mut toggle = div().flex().items_center().gap_1();
    for choice in [7u8, 14u8] {
        let button = Button::new(ElementId::Name(format!("stats-calendar-{choice}").into()))
            .label(if ui == UiLang::Zh {
                format!("近 {choice} 天")
            } else {
                format!("{choice} días")
            })
            .small()
            .outline()
            .selected(days == choice)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.stats.calendar_days = choice;
                cx.notify();
            }));
        toggle = toggle.child(
            div()
                .relative()
                .child(button)
                .children(calendar_probe_child(format!("cal-days-{choice}"))),
        );
    }

    let axis = div()
        .relative()
        .w(px(CALENDAR_AXIS_WIDTH))
        .flex_shrink_0()
        .h(px(CALENDAR_HEADER_HEIGHT
            + body_height
            + CALENDAR_BOTTOM_LABEL));
    let mut axis = axis;
    for hour in (0..=24).step_by(2) {
        let clock = (hour + 4) % 24;
        let y = CALENDAR_HEADER_HEIGHT + hour as f32 * CALENDAR_HOUR_HEIGHT;
        if hour == 20 {
            axis = axis.child(
                div()
                    .absolute()
                    .right_0()
                    .top(px(y - 15.))
                    .flex()
                    .flex_col()
                    .items_end()
                    .child(
                        div()
                            .text_size(px(9.))
                            .text_color(theme.muted_foreground)
                            .child(ui.text("次日", "Día sig.")),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child("00:00"),
                    ),
            );
        } else {
            let terminal = hour == 0 || hour == 24;
            axis = axis.child(
                div()
                    .absolute()
                    .right_0()
                    .top(px(y - 7.))
                    .text_size(px(11.))
                    .font_weight(if terminal {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if hour == 0 || hour == 24 || clock == 0 {
                        theme.foreground
                    } else {
                        theme.muted_foreground
                    })
                    .child(format!("{clock:02}:00")),
            );
        }
    }

    axis = axis.children(calendar_probe_child("cal-axis"));
    let mut header = div()
        .relative()
        .flex()
        .h(px(CALENDAR_HEADER_HEIGHT))
        .border_b_1()
        .border_color(theme.border);
    for (index, (date, naive)) in dates.iter().enumerate() {
        let is_current = date == &today_label;
        let selected = date == selected_day;
        let has_legacy =
            !legacy_rounds_for_day(&app.data.focus_sessions, date, &segmented).is_empty();
        let tooltip = calendar_day_tooltip(ui, date, *naive, is_current, has_legacy);
        let date_to_select = date.clone();
        let mut cell = div()
            .id(("focus-cal-date", index))
            .relative()
            .w(px(CALENDAR_DAY_WIDTH))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(1.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|cell| cell.bg(theme.accent.opacity(0.65)))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.handle(Action::StatsDay(date_to_select.clone()), window, cx);
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(is_current, |v| {
                        v.child(
                            div()
                                .size(px(4.))
                                .rounded_full()
                                .bg(theme.accent_foreground),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if selected {
                                theme.accent_foreground
                            } else {
                                theme.foreground
                            })
                            .child(calendar_date_label(ui, *naive)),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if selected {
                        theme.accent_foreground
                    } else {
                        theme.muted_foreground
                    })
                    .child(weekday_label(ui, *naive)),
            );
        if has_legacy {
            cell = cell.child(
                div()
                    .absolute()
                    .top(px(5.))
                    .right(px(5.))
                    .size(px(6.))
                    .rounded_full()
                    .border_1()
                    .border_color(theme.muted_foreground)
                    .bg(theme.background),
            );
        }
        if selected {
            cell = cell.child(
                div()
                    .absolute()
                    .bottom(px(3.))
                    .left(px((CALENDAR_DAY_WIDTH - 24.) / 2.))
                    .w(px(24.))
                    .h(px(2.))
                    .rounded_full()
                    .bg(theme.primary),
            );
        }
        if calendar_focused && calendar_keyboard == (index, 0) {
            cell = cell.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .rounded(px(6.))
                    .border_2()
                    .border_color(theme.foreground),
            );
        }
        cell = cell.children(calendar_probe_child(format!("cal-date-{index}")));
        header = header.child(cell);
    }
    header = header.children(calendar_probe_child("cal-header"));

    let mut body = div().flex().h(px(body_height));
    for (index, (date, _)) in dates.iter().enumerate() {
        body = body.child(calendar_day_track(
            app,
            &segments,
            &segmented,
            date,
            selected_day,
            index,
            index + 1 == dates.len(),
            now,
            body_height,
            &theme,
            ui,
            calendar_focused,
            calendar_keyboard,
            window,
            cx,
        ));
    }

    let calendar_grid = div()
        .relative()
        .flex()
        .flex_col()
        .min_w(px(f32::from(days) * CALENDAR_DAY_WIDTH))
        .child(header)
        .child(body)
        .child(div().h(px(CALENDAR_BOTTOM_LABEL)))
        .children(calendar_probe_child("cal-grid"));
    let calendar_width =
        CALENDAR_AXIS_WIDTH + CALENDAR_AXIS_GAP + f32::from(days) * CALENDAR_DAY_WIDTH;
    let mut calendar_body = div()
        .flex()
        .items_start()
        .gap(px(CALENDAR_AXIS_GAP))
        .w_full()
        .child(axis)
        .child(
            div()
                .id("focus-calendar-scroll")
                .relative()
                .flex_1()
                .min_w(px(0.))
                .overflow_x_scroll()
                .restrict_scroll_to_axis()
                .track_scroll(scroll_handle)
                .child(calendar_grid)
                .children(calendar_probe_child("cal-scroll")),
        );
    if let Some(focus) = app.stats.calendar_focus.as_ref() {
        let date_keys = dates
            .iter()
            .map(|(date, _)| date.clone())
            .collect::<Vec<_>>();
        let default_col = default_keyboard_col;
        calendar_body = calendar_body
            .track_focus(focus)
            .tab_index(0)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                let current = this
                    .stats
                    .calendar_keyboard
                    .map(|(column, row)| {
                        (column.min(date_keys.len().saturating_sub(1)), row.min(24))
                    })
                    .unwrap_or((default_col, 0));
                match key {
                    "left" | "right" | "up" | "down" => {
                        let (mut column, mut row) = current;
                        match key {
                            "left" => column = column.saturating_sub(1),
                            "right" => column = (column + 1).min(date_keys.len().saturating_sub(1)),
                            "up" => row = row.saturating_sub(1),
                            "down" => row = (row + 1).min(24),
                            _ => {}
                        }
                        this.stats.calendar_keyboard = Some((column, row));
                        cx.notify();
                        cx.stop_propagation();
                    }
                    "enter" | "space" => {
                        let (column, row) = current;
                        if let Some(date) = date_keys.get(column).cloned() {
                            this.handle(Action::StatsDay(date), window, cx);
                            this.stats.calendar_keyboard = Some((column, row));
                            if row > 0 {
                                this.stats.hour = Some(row - 1);
                                this.stats.focus_block = None;
                            }
                            cx.notify();
                            cx.stop_propagation();
                        }
                    }
                    _ => {}
                }
            }));
    }

    let mut selected_rounds = std::collections::BTreeSet::new();
    let mut selected_pause_ms = 0u64;
    for segment in &segments {
        if let Some(view) = clip_to_day(segment, selected_day, now) {
            selected_rounds.insert(segment.round_id.clone());
            selected_pause_ms += view.pause_ms();
        }
    }
    let selected_blocks = continuous_focus_blocks(&segments, selected_day, now);
    let selected_focus_ms: u64 = selected_blocks.iter().map(|block| block.duration_ms).sum();
    let selected_legacy = legacy_rounds_for_day(&app.data.focus_sessions, selected_day, &segmented);
    let selected_legacy_total: u64 = selected_legacy.iter().map(|(_, _, actual)| *actual).sum();

    let day_context = div()
        .flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(
            app.button(
                "stats-day-prev",
                format!("‹ {}", t(ui, "前一天", "Día anterior")),
                Action::StatsDay(previous.clone()),
                cx,
            )
            .small()
            .outline(),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!(
                            "{} · {}",
                            calendar_full_date(ui, selected_day, selected_date),
                            weekday_label(ui, selected_date)
                        )),
                )
                .when(is_today, |v| {
                    v.child(Tag::primary().small().child(ui.text("今天", "Hoy")))
                }),
        )
        .child(
            app.button(
                "stats-day-next",
                format!("{} ›", t(ui, "后一天", "Día siguiente")),
                Action::StatsDay(next.clone()),
                cx,
            )
            .small()
            .outline()
            .disabled(selected_date >= today),
        )
        .when(!is_today, |v| {
            v.child(
                app.button(
                    "stats-day-today",
                    ui.text("回到今天", "Volver a hoy"),
                    Action::StatsDay(String::new()),
                    cx,
                )
                .small()
                .outline(),
            )
        })
        .when(!selected_in_range, |v| {
            v.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(ui.text(
                        "所选日期不在图表范围内",
                        "La fecha seleccionada está fuera del intervalo",
                    )),
            )
        });

    let summary = div()
        .flex()
        .items_center()
        .gap_3()
        .flex_wrap()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(calendar_duration(
                            ui,
                            selected_focus_ms + selected_legacy_total,
                        )),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(ui.text("专注", "Enfoque")),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(match ui {
                    UiLang::Zh => format!("{} 轮", selected_rounds.len()),
                    UiLang::Es if selected_rounds.len() == 1 => "1 sesión".to_string(),
                    UiLang::Es => format!("{} sesiones", selected_rounds.len()),
                }),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(match ui {
                    UiLang::Zh => format!("轮内暂停 {}", calendar_duration(ui, selected_pause_ms)),
                    UiLang::Es => format!(
                        "Pausa en sesión {}",
                        calendar_duration(ui, selected_pause_ms)
                    ),
                }),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(match ui {
                    UiLang::Zh => format!("{} 条旧记录", selected_legacy.len()),
                    UiLang::Es if selected_legacy.len() == 1 => "1 registro antiguo".to_string(),
                    UiLang::Es => format!("{} registros antiguos", selected_legacy.len()),
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(ui.text("Chrome 使用", "Uso de Chrome")),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(format_minutes(
                            ui,
                            app.browser_usage.seconds_for_day(selected_day) as f64 / 60.,
                        )),
                ),
        );

    let mut feedback_title = ui
        .text(
            "选择时段或专注块查看详情",
            "Elige una franja o un bloque para ver detalles",
        )
        .to_string();
    let mut feedback_body = String::new();
    let mut feedback_selected = false;
    if let Some((block_day, start, _)) = &app.stats.focus_block
        && block_day == selected_day
        && let Some(block) = selected_blocks
            .iter()
            .find(|block| block.start_ms == *start)
    {
        feedback_selected = true;
        let range = format!(
            "{}–{}",
            calendar_display_time(ui, block.start_ms, selected_day),
            calendar_display_time(ui, block.end_ms, selected_day)
        );
        feedback_title = match ui {
            UiLang::Zh => format!("连续专注 {range}"),
            UiLang::Es => format!("Enfoque continuo {range}"),
        };
        feedback_body = calendar_duration(ui, block.duration_ms);
        if block.ongoing {
            feedback_body.push_str(" · ");
            feedback_body.push_str(ui.text("进行中", "En curso"));
        }
    }
    if !feedback_selected && let Some(hour) = app.stats.hour {
        let hours = hourly_focus(&segments, selected_day, now);
        if let Some(view) = hours.get(hour) {
            feedback_selected = true;
            feedback_title = calendar_hour_range(ui, hour);
            feedback_body = calendar_hour_status(ui, view);
        }
    }
    let feedback = div()
        .flex()
        .flex_col()
        .border_t_1()
        .border_color(theme.border)
        .pt_2()
        .child(
            div()
                .h(px(if compact { 54. } else { 36. }))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .line_height(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if feedback_selected {
                            theme.foreground
                        } else {
                            theme.muted_foreground
                        })
                        .child(feedback_title),
                )
                .when(!feedback_body.is_empty(), |v| {
                    v.child(
                        div()
                            .text_xs()
                            .line_height(px(14.))
                            .text_color(theme.muted_foreground)
                            .child(feedback_body),
                    )
                }),
        );

    let has_visible_legacy = !selected_legacy.is_empty()
        || dates.iter().any(|(date, _)| {
            !legacy_rounds_for_day(&app.data.focus_sessions, date, &segmented).is_empty()
        });
    let legend = div()
        .flex()
        .items_center()
        .gap_3()
        .flex_wrap()
        .pt_2()
        .text_size(px(11.))
        .text_color(theme.muted_foreground)
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .relative()
                        .w(px(12.))
                        .h(px(8.))
                        .rounded(px(2.))
                        .bg(theme.primary.opacity(0.20))
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(px(2.))
                                .bg(theme.primary),
                        ),
                )
                .child(ui.text("连续专注", "Enfoque continuo")),
        )
        .when(has_visible_legacy, |v| {
            v.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .size(px(7.))
                            .rounded_full()
                            .border_1()
                            .border_color(theme.muted_foreground)
                            .bg(theme.background),
                    )
                    .child(ui.text(
                        "旧记录：仅有结束时间和时长",
                        "Registros antiguos: solo hora de fin y duración",
                    )),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(3.))
                        .child(
                            div()
                                .size(px(4.))
                                .rounded_full()
                                .bg(theme.foreground.opacity(0.82)),
                        )
                        .child(div().w(px(4.)).h(px(1.)).bg(theme.foreground.opacity(0.82)))
                        .child(div().w(px(4.)).h(px(1.)).bg(theme.foreground.opacity(0.82)))
                        .child(div().w(px(4.)).h(px(1.)).bg(theme.foreground.opacity(0.82))),
                )
                .child(ui.text("当前时间", "Hora actual")),
        );

    let mut records = div()
        .flex()
        .flex_col()
        .gap_1()
        .border_t_1()
        .border_color(theme.border)
        .pt_3()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(ui.text("当日记录", "Registros del día")),
        );
    if selected_blocks.is_empty() && selected_legacy.is_empty() {
        records = records.child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(ui.text(
                    "这一天还没有专注记录。",
                    "No hay sesiones de enfoque ese día.",
                )),
        );
    } else {
        for (index, block) in selected_blocks.iter().enumerate() {
            let range = format!(
                "{}–{}",
                calendar_display_time(ui, block.start_ms, selected_day),
                calendar_display_time(ui, block.end_ms, selected_day)
            );
            let selected_row =
                app.stats
                    .focus_block
                    .as_ref()
                    .is_some_and(|(block_day, start, _)| {
                        block_day == selected_day && *start == block.start_ms
                    });
            let record_focus = {
                let mut handles = app.stats.calendar_record_focus.borrow_mut();
                while handles.len() <= index {
                    handles.push(cx.focus_handle().tab_index(0).tab_stop(true));
                }
                handles[index].clone()
            };
            let record_focused = record_focus.is_focused(window);
            let date_to_select = selected_day.to_string();
            let key_date = selected_day.to_string();
            let (block_start, block_end) = (block.start_ms, block.end_ms);
            records = records.child(
                div()
                    .id(("focus-cal-record-block", index))
                    .track_focus(&record_focus)
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .min_h(px(28.))
                    .px_2()
                    .py_1()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(selected_row, |v| {
                        v.bg(theme.primary.opacity(0.10))
                            .border_1()
                            .border_color(theme.accent_foreground)
                    })
                    .when(record_focused, |v| {
                        v.border_1().border_color(theme.foreground)
                    })
                    .hover(|v| v.bg(theme.muted.opacity(0.35)))
                    .child(div().size(px(7.)).rounded_full().bg(theme.primary))
                    .child(div().text_xs().child(range))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(calendar_duration(ui, block.duration_ms)),
                    )
                    .when(block.ongoing, |v| {
                        v.child(Tag::success().small().child(ui.text("进行中", "En curso")))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.handle(Action::StatsDay(date_to_select.clone()), window, cx);
                        this.stats.focus_block =
                            Some((date_to_select.clone(), block_start, block_end));
                        this.stats.hour = None;
                        cx.notify();
                    }))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            this.handle(Action::StatsDay(key_date.clone()), window, cx);
                            this.stats.focus_block =
                                Some((key_date.clone(), block_start, block_end));
                            this.stats.hour = None;
                            this.stats.calendar_keyboard = None;
                            cx.notify();
                            cx.stop_propagation();
                        }
                    })),
            );
        }
        for (index, (_, ended, actual)) in selected_legacy.iter().enumerate() {
            let ended_text = calendar_display_time(ui, *ended, selected_day);
            records = records.child(
                div()
                    .id(("focus-cal-record-legacy", index))
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .min_h(px(28.))
                    .px_2()
                    .py_1()
                    .child(
                        div()
                            .size(px(7.))
                            .rounded_full()
                            .border_1()
                            .border_color(theme.muted_foreground)
                            .bg(theme.background),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(ui.text("旧记录", "Registro antiguo")),
                    )
                    .child(div().text_xs().child(ended_text))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(calendar_duration(ui, *actual)),
                    ),
            );
        }
    }

    let chart_and_records = div()
        .flex()
        .flex_wrap()
        .items_start()
        .gap_4()
        .w_full()
        .child(
            div()
                .flex()
                .flex_col()
                .w(px(calendar_width))
                .max_w_full()
                .flex_shrink_0()
                .child(calendar_body)
                .child(legend),
        )
        .child(
            div()
                .flex_basis(px(220.))
                .flex_grow(1.)
                .flex_shrink_0()
                .max_w_full()
                .min_w_0()
                .child(records),
        );

    panel(cx)
        .w_full()
        .min_w_0()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .flex_wrap()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(ui.text("专注时间分布", "Distribución de enfoque")),
                        )
                        .child(
                            div().text_xs().text_color(theme.muted_foreground).child(
                                ui.text("04:00–次日 04:00", "04:00–04:00 del día siguiente"),
                            ),
                        ),
                )
                .child(toggle),
        )
        .child(day_context)
        .child(summary)
        .child(feedback)
        .child(chart_and_records)
}

#[allow(clippy::too_many_arguments)]
fn calendar_day_track(
    app: &AppView,
    segments: &[clarora_gpui::focus_periods::Segment],
    segmented: &std::collections::BTreeSet<String>,
    date: &str,
    selected_day: &str,
    column: usize,
    last: bool,
    now: u64,
    body_height: f32,
    theme: &Theme,
    ui: UiLang,
    keyboard_focused: bool,
    keyboard_pos: (usize, usize),
    window: &Window,
    cx: &mut Context<AppView>,
) -> AnyElement {
    use clarora_gpui::focus_periods::{
        clip_to_day, continuous_focus_blocks, day_bounds, hourly_focus, legacy_rounds_for_day,
    };
    let Some((day_start, day_end)) = day_bounds(date) else {
        return div().into_any_element();
    };
    let date_naive = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok();
    let date_text = date_naive
        .map(|naive| calendar_full_date(ui, date, naive))
        .unwrap_or_else(|| date.to_string());
    let selected = date == selected_day;
    let is_current_day = now >= day_start && now < day_end;
    let hours = hourly_focus(segments, date, now);
    let blocks = continuous_focus_blocks(segments, date, now);
    let legacy = legacy_rounds_for_day(&app.data.focus_sessions, date, segmented);
    let mut track = div()
        .id(SharedString::from(format!("focus-cal-track-{date}")))
        .relative()
        .w(px(CALENDAR_DAY_WIDTH))
        .flex_shrink_0()
        .h(px(body_height))
        .border_l_1()
        .border_color(theme.border.opacity(0.85))
        .when(last, |track| {
            track.border_r_1().border_color(theme.border.opacity(0.85))
        })
        .overflow_hidden();

    if is_current_day && now > day_start {
        let fraction = calendar_wall_fraction(now, date);
        track = track.child(
            div()
                .absolute()
                .top(relative(fraction))
                .left_0()
                .right_0()
                .bottom_0()
                .bg(theme.muted.opacity(0.36)),
        );
    }
    for hour in (2..24).step_by(2) {
        let top = hour as f32 * CALENDAR_HOUR_HEIGHT;
        let color = if hour == 20 {
            theme.muted_foreground.opacity(0.55)
        } else {
            theme.border
        };
        track = track.child(
            div()
                .absolute()
                .top(px(top))
                .left_0()
                .right_0()
                .h(px(1.))
                .bg(color),
        );
    }
    for hour in (1..24).step_by(2) {
        let top = hour as f32 * CALENDAR_HOUR_HEIGHT;
        track = track
            .child(
                div()
                    .absolute()
                    .top(px(top))
                    .left_0()
                    .w(px(4.))
                    .h(px(1.))
                    .bg(theme.border.opacity(0.85)),
            )
            .child(
                div()
                    .absolute()
                    .top(px(top))
                    .right_0()
                    .w(px(4.))
                    .h(px(1.))
                    .bg(theme.border.opacity(0.85)),
            );
    }
    track = track.child(
        div()
            .absolute()
            .top(px(body_height - 1.))
            .left_0()
            .right_0()
            .h(px(1.))
            .bg(theme.border),
    );
    for (hour, view) in hours.iter().enumerate() {
        let tooltip = calendar_hour_tooltip(ui, &date_text, hour, view);
        let active = selected && app.stats.focus_block.is_none() && app.stats.hour == Some(hour);
        let keyboard_hour = keyboard_focused && keyboard_pos == (column, hour + 1);
        let date_to_select = date.to_string();
        track = track.child(
            div()
                .id(("focus-cal-hour", column * 24 + hour))
                .absolute()
                .top(px(hour as f32 * CALENDAR_HOUR_HEIGHT))
                .left_0()
                .right_0()
                .h(px(CALENDAR_HOUR_HEIGHT))
                .rounded(px(3.))
                .cursor_pointer()
                .when(active, |cell| {
                    cell.bg(theme.primary.opacity(0.10))
                        .border_1()
                        .border_color(theme.accent_foreground)
                })
                .hover(|cell| cell.bg(theme.secondary_hover.opacity(0.5)))
                .when(keyboard_hour, |cell| {
                    cell.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .border_2()
                            .border_color(theme.foreground),
                    )
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.handle(Action::StatsDay(date_to_select.clone()), window, cx);
                    this.stats.hour = Some(hour);
                    this.stats.focus_block = None;
                    cx.notify();
                }))
                .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                .children(calendar_probe_child(format!("cal-hour-{column}-{hour}"))),
        );
    }
    if selected {
        track = track.child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(1.))
                .bg(theme.primary.opacity(0.52)),
        );
    }
    let block_pieces: Vec<_> = blocks
        .iter()
        .map(|block| calendar_wall_pieces(block.start_ms, block.end_ms, date))
        .collect();
    let block_spans: Vec<(f32, f32)> = block_pieces
        .iter()
        .map(|pieces| {
            let top = pieces
                .iter()
                .map(|(top, _, _)| *top)
                .fold(f32::INFINITY, f32::min);
            let bottom = pieces
                .iter()
                .map(|(_, bottom, _)| *bottom)
                .fold(f32::NEG_INFINITY, f32::max);
            (
                if top.is_finite() { top } else { 0. },
                if bottom.is_finite() { bottom } else { 0. },
            )
        })
        .collect();
    for (block_index, block) in blocks.iter().enumerate() {
        let selected_block = selected
            && app
                .stats
                .focus_block
                .as_ref()
                .is_some_and(|(block_day, start, _end)| {
                    block_day == date && *start == block.start_ms
                });
        let range = format!(
            "{}–{}",
            calendar_display_time(ui, block.start_ms, date),
            calendar_display_time(ui, block.end_ms, date),
        );
        let tooltip = calendar_block_tooltip(ui, &range, block.duration_ms, block.ongoing);
        let date_to_select = date.to_string();
        let (block_start, block_end) = (block.start_ms, block.end_ms);
        let clipped_start = block.start_ms == day_start
            && segments
                .iter()
                .filter(|segment| segment.is_focus())
                .filter_map(|segment| clip_to_day(segment, date, now))
                .any(|view| view.clipped_start && view.start_ms <= block.start_ms);
        let clipped_end = block.end_ms == day_end
            && segments
                .iter()
                .filter(|segment| segment.is_focus())
                .filter_map(|segment| clip_to_day(segment, date, now))
                .any(|view| view.clipped_end && view.end_ms >= block.end_ms.saturating_sub(1_000));
        let pieces = block_pieces[block_index].clone();
        let piece_count = pieces.len();
        for (piece_index, (top, bottom, lane)) in pieces.into_iter().enumerate() {
            let band_width = CALENDAR_DAY_WIDTH - 2. * CALENDAR_BLOCK_INSET;
            let (left, width, available_inner) = match lane {
                Some(lane) => {
                    let gap = 2.;
                    let half = (band_width - gap) / 2.;
                    (
                        CALENDAR_BLOCK_INSET + if lane == 0 { 0. } else { half + gap },
                        half,
                        half - 8.,
                    )
                }
                None => (CALENDAR_BLOCK_INSET, band_width, band_width - 8.),
            };
            let top_px = top * body_height;
            let height_px = ((bottom - top) * body_height).max(2.);
            let extra = ((12. - height_px) / 2.).max(0.);
            let prev_bottom = block_index
                .checked_sub(1)
                .and_then(|index| block_spans.get(index))
                .map(|(_, bottom)| *bottom)
                .filter(|bottom| *bottom <= top);
            let next_top = block_spans
                .get(block_index + 1)
                .map(|(top, _)| *top)
                .filter(|top| *top >= bottom);
            let mut hit_top = (top_px - extra).max(0.);
            if let Some(prev) = prev_bottom {
                hit_top = hit_top.max(((prev + top) * 0.5) * body_height);
            }
            let mut hit_bottom = (top_px + height_px + extra).min(body_height);
            if let Some(next) = next_top {
                hit_bottom = hit_bottom.min(((bottom + next) * 0.5) * body_height);
            }
            let hit_top = hit_top.min(top_px).max(0.);
            let hit_bottom = hit_bottom.max(hit_top).min(body_height);
            let hit_height = (hit_bottom - hit_top).max(0.5);
            let mut inner = div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(top_px - hit_top))
                .h(px(height_px))
                .overflow_hidden()
                .rounded(px(if height_px < 6. {
                    (height_px / 2.).min(3.)
                } else {
                    3.
                }))
                .when(clipped_start, |v| v.rounded_t(px(0.)))
                .when(clipped_end, |v| v.rounded_b(px(0.)))
                .bg(if block.ongoing {
                    theme.primary.opacity(0.32)
                } else {
                    theme.primary.opacity(0.20)
                })
                .when(selected_block, |v| {
                    v.border_1().border_color(theme.accent_foreground)
                })
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.))
                        .bg(theme.primary),
                )
                .when(block.ongoing, |v| {
                    v.child(
                        div()
                            .absolute()
                            .right_0()
                            .top_0()
                            .bottom_0()
                            .w(px(2.))
                            .bg(theme.primary),
                    )
                });
            if piece_count == 1 && height_px >= 24. {
                let minutes = (block.duration_ms as f64 / 60_000.).round() as u64;
                if minutes >= 1 {
                    let label = match ui {
                        UiLang::Zh => format!("{minutes} 分"),
                        UiLang::Es => format!("{minutes} min"),
                    };
                    let mut style = window.text_style();
                    style.font_weight = FontWeight::SEMIBOLD;
                    let run = TextRun {
                        len: label.len(),
                        font: style.font(),
                        color: theme.foreground,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let measured = window
                        .text_system()
                        .layout_line(SharedString::from(label.clone()), px(10.), &[run], None)
                        .width;
                    if f32::from(measured) <= available_inner {
                        inner = inner.child(
                            div().w_full().flex().justify_center().pt(px(5.)).child(
                                div()
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(label),
                            ),
                        );
                    }
                }
            }
            let id = if piece_index == 0 {
                ("focus-cal-block", column * 100 + block_index)
            } else {
                ("focus-cal-block-piece", block_index * 100 + piece_index)
            };
            let piece_tooltip = tooltip.clone();
            let piece_date = date_to_select.clone();
            let hit = div()
                .id(id)
                .absolute()
                .top(px(hit_top))
                .left(px(left))
                .w(px(width))
                .h(px(hit_height))
                .cursor_pointer()
                .tooltip(move |window, cx| Tooltip::new(piece_tooltip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.handle(Action::StatsDay(piece_date.clone()), window, cx);
                    this.stats.focus_block = Some((piece_date.clone(), block_start, block_end));
                    this.stats.hour = None;
                    cx.notify();
                }))
                .child(inner)
                .children(calendar_probe_child(format!(
                    "cal-block-{column}-{block_index}-{piece_index}"
                )));
            track = track.child(hit);
        }
    }
    for (legacy_index, (_, ended, actual)) in legacy.iter().enumerate() {
        if *ended < day_start || *ended >= day_end {
            continue;
        }
        let center_y = calendar_wall_fraction(*ended, date) * body_height;
        let hit_top = (center_y - 7.).clamp(0., (body_height - 14.).max(0.));
        let tooltip =
            calendar_legacy_tooltip(ui, &calendar_display_time(ui, *ended, date), *actual);
        track = track.child(
            div()
                .id(("focus-cal-legacy", column * 100 + legacy_index))
                .absolute()
                .top(px(hit_top))
                .left(px(CALENDAR_DAY_WIDTH - 16.))
                .size(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                .child(
                    div()
                        .size(px(7.))
                        .rounded_full()
                        .border_1()
                        .border_color(theme.muted_foreground)
                        .bg(theme.background),
                )
                .children(calendar_probe_child(format!(
                    "cal-legacy-{column}-{legacy_index}"
                ))),
        );
    }
    if is_current_day {
        let top = calendar_wall_fraction(now, date);
        let y = top * body_height;
        let mut line = div()
            .absolute()
            .top(px(y - 2.))
            .left(px(3.))
            .right(px(18.))
            .h(px(4.))
            .flex()
            .items_center()
            .gap(px(3.))
            .child(
                div()
                    .size(px(4.))
                    .rounded_full()
                    .bg(theme.foreground.opacity(0.82)),
            );
        for _ in 0..5 {
            line = line.child(div().w(px(4.)).h(px(1.)).bg(theme.foreground.opacity(0.82)));
        }
        line = line.children(calendar_probe_child(format!("cal-now-{column}")));
        track = track.child(line);
    }
    track = track.children(calendar_probe_child(format!("cal-track-{column}")));
    track.into_any_element()
}

fn audio_playback_stats(app: &AppView, ui: UiLang, cx: &Context<AppView>) -> Div {
    if app.data.audio_stats.is_empty() {
        return empty_state(
            ui,
            "暂无音频播放记录",
            "Sin reproducciones de audio",
            "播放音频后会按累计时长排行。",
            "El tiempo de reproducción acumulado aparecerá aquí.",
        );
    }
    let maximum = app
        .data
        .audio_stats
        .iter()
        .filter_map(|row| row["seconds"].as_f64())
        .fold(0., f64::max);
    let mut list = div().flex().flex_col().gap_2().max_w(px(680.));
    for row in app.data.audio_stats.iter().take(10) {
        let name = row["name"]
            .as_str()
            .unwrap_or(t(ui, "未命名音频", "Audio sin nombre"));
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
                        .w(px(88.))
                        .text_right()
                        .text_sm()
                        .child(format!("{:.1} min", seconds / 60.)),
                ),
        );
    }
    list
}
