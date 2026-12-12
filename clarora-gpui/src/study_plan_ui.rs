//! Daily study roadmap view (`"plan"` page).
use super::*;
use clarora_gpui::study_plan::{
    MaterialRef, NextTarget, PlanChapter, PlanGoal, PlanItem, PlanStation, StudyPlan, display_title,
};
use gpui_component::StyledExt;

#[derive(Clone, Debug)]
pub(crate) enum Command {
    SelectPlan(String),
    SelectChapter(usize),
    SelectStation(usize),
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

fn chapter_label(ui: UiLang, chapter: &PlanChapter, _index: usize) -> String {
    let done = chapter.done_stations();
    let total = chapter.stations.len();
    let title = truncate_chars(&chapter.title, 14);
    match ui {
        UiLang::Zh => format!("{title} · {done}/{total} 站"),
        UiLang::Es => format!("{title} · {done}/{total} est."),
    }
}

fn station_title(ui: UiLang, station: &PlanStation) -> String {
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

fn primary_label(ui: UiLang, item: &PlanItem) -> String {
    let title = truncate_chars(&item.title, 28);
    match ui {
        UiLang::Zh => {
            if item.material_ref.is_some() {
                format!("打开下一项 · {title}")
            } else {
                format!("标记完成 · {title}")
            }
        }
        UiLang::Es => {
            if item.material_ref.is_some() {
                format!("Abrir siguiente · {title}")
            } else {
                format!("Marcar completada · {title}")
            }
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

        let budget = plan.visual.daily_budget.clamp(15, 120);
        let base_budget = plan.goal.daily_minutes.max(15);
        let current_station = plan
            .chapters
            .get(active_chapter_idx)
            .and_then(|ch| ch.stations.get(active_station_idx));
        let selected_is_active = !plan_complete
            && chapter_idx == active_chapter_idx
            && selected_station_idx == active_station_idx;
        let just_completed =
            self.study_plan.just_completed_station.as_deref() == Some(station.id.as_str());
        let editing = self.study_plan.edit_station;
        let can_change = !station.is_done() && (selected_is_active || just_completed || editing);
        let can_edit_completed = station.is_done() && (just_completed || editing);

        let plan_name = display_title(&plan.title);
        let summary = if plan.summary.is_empty() {
            ui.text(
                "每天完成当前站的一小步，进度会自动保存",
                "Completa un paso de la estación actual; el progreso se guarda solo",
            )
            .to_string()
        } else {
            plan.summary.clone()
        };
        let ink = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;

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

        let more_options = std::iter::once((
            ui.text("+ 新建路线", "+ Nueva ruta").to_string(),
            Action::StudyPlan(Command::ToggleCreate(true)),
            false,
            false,
        ))
        .chain([15u16, 30, 45, 60].into_iter().map(|mins| {
            (
                match ui {
                    UiLang::Zh => format!("每日预算 {mins} 分钟"),
                    UiLang::Es => format!("Tiempo diario {mins} min"),
                },
                Action::StudyPlan(Command::SetBudget(mins)),
                budget == mins,
                false,
            )
        }))
        .chain(std::iter::once((
            ui.text("删除当前路线", "Eliminar ruta actual").to_string(),
            Action::StudyPlan(Command::DeleteActive),
            false,
            false,
        )))
        .collect::<Vec<_>>();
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
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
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
                    .child(div().text_xs().text_color(muted).child(summary)),
            )
            .child(div().flex().items_center().gap_1().child(more_button));

        let overall_done = plan.done_stations();
        let overall_total = plan.total_stations();
        let chapter_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .font_semibold()
                    .text_color(muted)
                    .mr_1()
                    .child(ui.text("章节", "Capítulos")),
            )
            .children(plan.chapters.iter().enumerate().map(|(ci, ch)| {
                let marker = if ch.is_done() {
                    "✓ "
                } else if ci == active_chapter_idx {
                    "● "
                } else {
                    ""
                };
                self.button(
                    format!("plan-chapter-{ci}"),
                    format!("{marker}{}", chapter_label(ui, ch, ci)),
                    Action::StudyPlan(Command::SelectChapter(ci)),
                    cx,
                )
                .xsmall()
                .selected(ci == chapter_idx)
            }))
            .child(
                div()
                    .ml_auto()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(cx.theme().secondary)
                    .text_xs()
                    .text_color(muted)
                    .child(format!(
                        "{} {overall_done}/{overall_total}",
                        ui.text("总进度", "Progreso")
                    )),
            );

        let locator = if plan_complete {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(cx.theme().secondary)
                .text_xs()
                .text_color(ink)
                .child(
                    div()
                        .font_semibold()
                        .child(ui.text("🎉 全部路线已完成", "🎉 Ruta completa")),
                )
                .child(div().text_color(muted).child(ui.text(
                    "可以从终点重新回看，也可以开启一条新路线。",
                    "Puedes revisar el final o empezar una ruta nueva.",
                )))
                .into_any_element()
        } else if chapter_idx == active_chapter_idx && selected_station_idx == active_station_idx {
            div().into_any_element()
        } else if let Some(current) = current_station {
            let same_chapter = chapter_idx == active_chapter_idx;
            let same_station = same_chapter && selected_station_idx == active_station_idx;
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(cx.theme().secondary)
                .text_xs()
                .text_color(ink)
                .child(div().font_semibold().child(ui.text("当前学习", "En curso")))
                .child(div().text_color(muted).child(match ui {
                    UiLang::Zh => format!(
                        "第 {} 章 · 第 {} 站 · {}（{}/{} 项）",
                        active_chapter_idx + 1,
                        active_station_idx + 1,
                        truncate_chars(&current.title, 26),
                        current.done_count(),
                        current.items.len()
                    ),
                    UiLang::Es => format!(
                        "Cap. {} · Est. {} · {} ({}/{} pasos)",
                        active_chapter_idx + 1,
                        active_station_idx + 1,
                        truncate_chars(&current.title, 26),
                        current.done_count(),
                        current.items.len()
                    ),
                }))
                .when(!same_station, |v| {
                    v.child(
                        self.button(
                            if same_chapter {
                                "plan-return-current"
                            } else {
                                "plan-return-current-chapter"
                            },
                            if same_chapter {
                                ui.text("回到当前站", "Volver a la estación actual")
                            } else {
                                ui.text("回到当前章", "Volver al capítulo actual")
                            },
                            if same_chapter {
                                Action::StudyPlan(Command::SelectStation(active_station_idx))
                            } else {
                                Action::StudyPlan(Command::SelectChapter(active_chapter_idx))
                            },
                            cx,
                        )
                        .xsmall()
                        .outline(),
                    )
                })
                .into_any_element()
        } else {
            div().into_any_element()
        };

        let mut route = div()
            .flex()
            .flex_col()
            .gap_2()
            .pl_3()
            .border_l_2()
            .border_color(cx.theme().border);
        let station_count = chapter.stations.len();
        for (si, st) in chapter.stations.iter().enumerate() {
            let selected = si == selected_station_idx;
            let is_active =
                !plan_complete && chapter_idx == active_chapter_idx && si == active_station_idx;
            let done = st.is_done();
            let indicator = || {
                div()
                    .size(px(24.))
                    .flex_none()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(if done || is_active {
                        cx.theme().primary
                    } else {
                        cx.theme().border
                    })
                    .bg(if done {
                        cx.theme().primary
                    } else if is_active {
                        cx.theme().primary.opacity(0.12)
                    } else {
                        cx.theme().secondary
                    })
                    .text_xs()
                    .font_semibold()
                    .text_color(if done {
                        cx.theme().primary_foreground
                    } else if is_active {
                        cx.theme().primary
                    } else {
                        muted
                    })
                    .child(if done {
                        "✓".to_string()
                    } else if is_active {
                        "●".to_string()
                    } else {
                        "○".to_string()
                    })
            };

            if !selected {
                let title = truncate_chars(&station_title(ui, st), 42);
                let meta = match ui {
                    UiLang::Zh => format!(
                        "{} · {}/{} 项",
                        station_status(ui, st, is_active),
                        st.done_count(),
                        st.items.len()
                    ),
                    UiLang::Es => format!(
                        "{} · {}/{} pasos",
                        station_status(ui, st, is_active),
                        st.done_count(),
                        st.items.len()
                    ),
                };
                route = route.child(
                    div()
                        .id(SharedString::from(format!("plan-station-{si}")))
                        .flex()
                        .items_center()
                        .gap_2()
                        .w_full()
                        .px_2()
                        .py_2()
                        .rounded_lg()
                        .cursor_pointer()
                        .when(is_active, |v| v.bg(cx.theme().secondary))
                        .hover(|v| v.bg(cx.theme().accent))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.handle(Action::StudyPlan(Command::SelectStation(si)), window, cx);
                        }))
                        .child(indicator())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .text_color(if done { muted } else { ink })
                                .child(format!("{}. {title}", st.station_index)),
                        )
                        .child(div().flex_none().text_xs().text_color(muted).child(meta)),
                );
                continue;
            }

            let station_done = st.is_done();
            let status = station_status(ui, st, is_active);
            let remaining_next = st
                .next_undone()
                .map(|item| item.scaled_minutes(base_budget, budget));
            let remaining_total: u16 = st
                .items
                .iter()
                .filter(|item| !item.done)
                .map(|item| item.scaled_minutes(base_budget, budget))
                .sum();
            let mut tasks = div().flex().flex_col().gap_2();
            for (ii, item) in st.items.iter().enumerate() {
                let item_id = item.id.clone();
                let mins = item.scaled_minutes(base_budget, budget);
                let is_next_manual = !item.done
                    && item.material_ref.is_none()
                    && st.next_undone().is_some_and(|next| next.id == item.id);
                let mut row = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(if item.done {
                        cx.theme().primary.opacity(0.45)
                    } else {
                        cx.theme().border
                    })
                    .bg(if item.done {
                        cx.theme().secondary
                    } else {
                        cx.theme().background
                    });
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
                        .xsmall();
                    row = row.child(if is_next_manual {
                        check.primary()
                    } else {
                        check.selected(item.done)
                    });
                } else {
                    row = row.child(
                        div()
                            .flex_none()
                            .min_w(px(52.))
                            .text_xs()
                            .text_color(if item.done { cx.theme().primary } else { muted })
                            .child(if item.done {
                                ui.text("✓ 已完成", "✓ Hecha")
                            } else {
                                ui.text("待完成", "Pendiente")
                            }),
                    );
                }
                row = row
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(150.))
                            .text_sm()
                            .text_color(if item.done { muted } else { ink })
                            .child(item.title.clone()),
                    )
                    .child(div().flex_none().text_xs().text_color(muted).child(format!(
                        "{} {mins} {}",
                        ui.text("约", "aprox."),
                        ui.text("分钟", "min")
                    )));
                if let Some(mref) = &item.material_ref {
                    let jump_label = match ui {
                        UiLang::Zh => format!("↗ {}", mref.short_label_zh()),
                        UiLang::Es => format!("↗ {}", mref.short_label_es()),
                    };
                    row = row.child(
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
                tasks = tasks.child(row);
            }

            let next_target = plan.next_target_after(chapter_idx, selected_station_idx);
            let next_cta: Option<(String, Action)> =
                if !station_done && (can_change || can_edit_completed) {
                    st.next_undone().and_then(|item| {
                        item.material_ref.as_ref().map(|mref| {
                            (
                                primary_label(ui, item),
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
                        NextTarget::Station(next) => {
                            let name = chapter
                                .stations
                                .get(next)
                                .map(|s| truncate_chars(&s.title, 24))
                                .unwrap_or_default();
                            (
                                match ui {
                                    UiLang::Zh => format!("进入下一站 · {name}"),
                                    UiLang::Es => format!("Ir a la siguiente estación · {name}"),
                                },
                                Action::StudyPlan(Command::SelectStation(next)),
                            )
                        }
                        NextTarget::Chapter(next) => {
                            let name = plan
                                .chapters
                                .get(next)
                                .map(|c| truncate_chars(&c.title, 24))
                                .unwrap_or_default();
                            (
                                match ui {
                                    UiLang::Zh => format!("进入下一章 · {name}"),
                                    UiLang::Es => format!("Ir al siguiente capítulo · {name}"),
                                },
                                Action::StudyPlan(Command::SelectChapter(next)),
                            )
                        }
                        NextTarget::NewRoute => (
                            ui.text("🎉 路线完成 · 开启新路线", "🎉 Ruta completa · Nueva ruta")
                                .to_string(),
                            Action::StudyPlan(Command::ToggleCreate(true)),
                        ),
                    })
                } else if plan_complete {
                    Some((
                        ui.text("查看路线终点", "Ver el final de la ruta")
                            .to_string(),
                        Action::StudyPlan(Command::SelectChapter(plan.chapters.len() - 1)),
                    ))
                } else {
                    Some(if chapter_idx == active_chapter_idx {
                        (
                            ui.text("回到当前站", "Volver a la estación actual")
                                .to_string(),
                            Action::StudyPlan(Command::SelectStation(active_station_idx)),
                        )
                    } else {
                        (
                            ui.text("回到当前章", "Volver al capítulo actual")
                                .to_string(),
                            Action::StudyPlan(Command::SelectChapter(active_chapter_idx)),
                        )
                    })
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

            let mut detail = div()
                .flex()
                .flex_col()
                .gap_3()
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(if is_active || just_completed {
                    cx.theme().primary.opacity(0.55)
                } else {
                    cx.theme().border
                })
                .bg(cx.theme().background)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(if is_active || just_completed {
                            cx.theme().secondary
                        } else {
                            cx.theme().background
                        })
                        .child(indicator())
                        .child(
                            div()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_base()
                                        .font_semibold()
                                        .text_color(ink)
                                        .child(station_title(ui, st)),
                                )
                                .child(div().text_xs().text_color(muted).child(match ui {
                                    UiLang::Zh => format!(
                                        "第 {} 站 / 共 {} 站 · {status}",
                                        st.station_index, station_count
                                    ),
                                    UiLang::Es => format!(
                                        "Estación {} / {} · {status}",
                                        st.station_index, station_count
                                    ),
                                })),
                        )
                        .when(station_done && !can_edit_completed, |v| {
                            v.child(
                                self.button(
                                    "plan-edit-station",
                                    ui.text("更正本站标记", "Corregir esta estación"),
                                    Action::StudyPlan(Command::EditStation(true)),
                                    cx,
                                )
                                .xsmall()
                                .ghost(),
                            )
                        })
                        .when(can_edit_completed && editing, |v| {
                            v.child(
                                self.button(
                                    "plan-finish-edit",
                                    ui.text("完成更正", "Terminar corrección"),
                                    Action::StudyPlan(Command::EditStation(false)),
                                    cx,
                                )
                                .xsmall()
                                .ghost(),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_3()
                        .text_xs()
                        .text_color(muted)
                        .child(format!(
                            "{}：{} · {} {}/{}",
                            ui.text("目标", "Meta"),
                            st.goal,
                            ui.text("任务", "Pasos"),
                            st.done_count(),
                            st.items.len()
                        ))
                        .when_some(remaining_next, |v, mins| {
                            v.child(format!(
                                "{} {mins} {}",
                                ui.text("下一步约", "Siguiente aprox."),
                                ui.text("分钟", "min")
                            ))
                        })
                        .when(remaining_next.is_some(), |v| {
                            v.child(format!(
                                "{} {remaining_total} {}",
                                ui.text("本站剩余", "Quedan"),
                                ui.text("分钟", "min")
                            ))
                        }),
                )
                .when_some(cta, |v, cta| v.child(cta))
                .when_some(notice, |v, notice| v.child(notice))
                .child(tasks);
            if !st.reason.is_empty() {
                detail = detail.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(cx.theme().secondary)
                        .text_xs()
                        .text_color(muted)
                        .child(st.reason.clone()),
                );
            }
            if editing && !can_change {
                detail = detail.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(cx.theme().primary.opacity(0.35))
                        .text_xs()
                        .text_color(ink)
                        .child(ui.text(
                            "更正模式：这里的改动会立即保存，完成后可回到当前学习位置。",
                            "Modo corrección: los cambios se guardan al instante. Puedes volver a tu estación actual al terminar.",
                        )),
                );
            }
            route = route.child(
                div()
                    .flex()
                    .items_start()
                    .gap_1()
                    .w_full()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .w(px(28.))
                            .flex_none()
                            .pt_1()
                            .child(indicator()),
                    )
                    .child(div().flex_1().min_w_0().child(detail)),
            );
        }

        let chapter_reward = if chapter.is_done() {
            Some(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(cx.theme().secondary)
                    .text_xs()
                    .text_color(muted)
                    .child(format!(
                        "🏅 {} · {} {}/{}",
                        ui.text("本章奖励", "Recompensa del capítulo"),
                        ui.text("已完成", "Completadas"),
                        chapter.done_stations(),
                        chapter.stations.len()
                    ))
                    .child(
                        div().text_color(ink).child(
                            chapter
                                .stations
                                .iter()
                                .filter(|s| s.is_done())
                                .map(|s| s.stamp_label.clone())
                                .collect::<Vec<_>>()
                                .join(" · "),
                        ),
                    )
                    .into_any_element(),
            )
        } else {
            None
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
            .child(chapter_row)
            .child(locator)
            .child(route)
            .children(chapter_reward)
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
                                    "按本机资料排成 5 站一章的每日路线：听懂真实材料、复习闪卡、开口复述并完成写作或阅读产出。支持离线秒开或 AI 智能规划。",
                                    "Organiza tus materiales en capítulos de 5 estaciones: escucha real, repaso de tarjetas, expresión oral y una salida de escritura o lectura. Offline o con IA.",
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
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text("3. 每日时长：", "3. Tiempo diario:")),
                    )
                    .children([15u16, 30, 45, 60].into_iter().map(|mins| {
                        self.button(
                            format!("plan-draft-min-{mins}"),
                            format!("{mins} {}", ui.text("分钟", "min")),
                            Action::StudyPlan(Command::SetDraftMinutes(mins)),
                            cx,
                        )
                        .small()
                        .selected(draft.daily_minutes == mins)
                    })),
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

    pub(super) fn draft_goal(&self, cx: &Context<Self>) -> PlanGoal {
        let mut goal = self.study_plan.draft.clone();
        let desc = self.value(InputKey::PlanGoal, cx).trim().to_string();
        if !desc.is_empty() {
            goal.description = desc;
        }
        let days = self
            .value(InputKey::PlanDays, cx)
            .trim()
            .parse::<u16>()
            .unwrap_or(goal.days)
            .clamp(5, 30);
        goal.days = days;
        goal
    }
}
