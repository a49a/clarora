//! Study plan domain commands: offline/AI roadmap generation, check-ins, and material deep links.
use super::*;
use clarora_gpui::study_plan::{self, MaterialRef, StudyPlan};

pub(super) enum Command {
    Ui(study_plan_ui::Command),
}

pub(super) enum Completed {
    Created(Box<StudyPlan>),
}

impl Command {
    pub(super) fn effects(&self, _app: &AppView) -> Effects {
        Effects::default()
    }

    pub(super) fn execute(
        self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        let Command::Ui(cmd) = self;
        match cmd {
            study_plan_ui::Command::SelectPlan(id) => {
                app.study_plan.selected_id = Some(id);
                if let Some((ch, st)) = app.active_study_plan().map(|plan| {
                    let ch = plan.active_chapter_index();
                    (ch, plan.active_station_in_chapter(ch))
                }) {
                    app.study_plan.chapter_idx = ch;
                    app.study_plan.station_idx = st;
                }
                app.study_plan.just_completed_station = None;
                app.study_plan.edit_station = false;
                app.study_plan.creating = false;
                app.study_plan.notice.clear();
                cx.notify();
            }
            study_plan_ui::Command::SelectChapter(ch) => {
                app.study_plan.chapter_idx = ch;
                if let Some(plan) = app.active_study_plan() {
                    app.study_plan.station_idx = plan.active_station_in_chapter(ch);
                }
                app.study_plan.just_completed_station = None;
                app.study_plan.edit_station = false;
                app.study_plan.notice.clear();
                cx.notify();
            }
            study_plan_ui::Command::SelectStation(st) => {
                app.study_plan.station_idx = st;
                app.study_plan.just_completed_station = None;
                app.study_plan.edit_station = false;
                app.study_plan.notice.clear();
                cx.notify();
            }
            study_plan_ui::Command::SelectDay(ch, st) => {
                let valid = app.active_study_plan().is_some_and(|plan| {
                    plan.chapters
                        .get(ch)
                        .and_then(|chapter| chapter.stations.get(st))
                        .is_some()
                });
                if valid {
                    app.study_plan.chapter_idx = ch;
                    app.study_plan.station_idx = st;
                    app.study_plan.just_completed_station = None;
                    app.study_plan.edit_station = false;
                    app.study_plan.notice.clear();
                    cx.notify();
                }
            }
            study_plan_ui::Command::EditStation(open) => {
                app.study_plan.edit_station = open;
                cx.notify();
            }
            study_plan_ui::Command::ToggleItem(item_id) => {
                let Some(plan) = app.active_study_plan().cloned() else {
                    return Ok(());
                };
                let plan_id = plan.id.clone();
                let chapter_idx = app
                    .study_plan
                    .chapter_idx
                    .min(plan.chapters.len().saturating_sub(1));
                let Some(chapter) = plan.chapters.get(chapter_idx) else {
                    return Ok(());
                };
                let station_idx = app
                    .study_plan
                    .station_idx
                    .min(chapter.stations.len().saturating_sub(1));
                let Some(station) = chapter.stations.get(station_idx) else {
                    return Ok(());
                };
                // The command may be replayed after the visible station moved.
                // Only the selected station may change, and only when it is the
                // real current station, the just-completed hold, or explicitly
                // in correction mode.
                if !station.items.iter().any(|item| item.id == item_id) {
                    return Ok(());
                }
                let active_chapter = plan.active_chapter_index();
                let active_station = plan.active_station_in_chapter(active_chapter);
                let is_current = !plan.is_complete()
                    && chapter_idx == active_chapter
                    && station_idx == active_station;
                let just_completed =
                    app.study_plan.just_completed_station.as_deref() == Some(station.id.as_str());
                if !(is_current || just_completed || app.study_plan.edit_station) {
                    return Ok(());
                }
                let was_done = station.is_done();
                let chapter_was_done = chapter.is_done();
                let station_id = station.id.clone();
                let (updated, stamp) =
                    study_plan::store::toggle_item(&app.lib, &plan_id, &item_id)?;
                let updated_chapter = updated.chapters.get(chapter_idx);
                let updated_station = updated_chapter.and_then(|c| c.stations.get(station_idx));
                let station_done = updated_station.is_some_and(|s| s.is_done());
                let chapter_done = updated_chapter.is_some_and(|c| c.is_done());
                let plan_complete = updated.is_complete();
                app.replace_study_plan(updated);

                if station_done && !was_done {
                    app.study_plan.chapter_idx = chapter_idx;
                    app.study_plan.station_idx = station_idx;
                    app.study_plan.just_completed_station = Some(station_id);
                    app.study_plan.edit_station = false;
                    let timed_v2 = plan.is_timed_v2();
                    app.study_plan.notice = if let Some(stamp_label) = stamp {
                        if plan_complete {
                            match app.ui_lang {
                                UiLang::Zh if timed_v2 => format!(
                                    "🎉 整条路线完成！最后一天已盖章「{stamp_label}」。可以回看或开启新路线。"
                                ),
                                UiLang::Zh => format!(
                                    "🎉 整条路线完成！最后一站已盖章「{stamp_label}」。可以回看或开启新路线。"
                                ),
                                UiLang::Es if timed_v2 => format!(
                                    "🎉 ¡Ruta completa! Último día sellado «{stamp_label}». Puedes revisar o empezar otra ruta."
                                ),
                                UiLang::Es => format!(
                                    "🎉 ¡Ruta completa! Último sello «{stamp_label}». Puedes revisar o empezar otra ruta."
                                ),
                            }
                        } else if chapter_done && !chapter_was_done {
                            match app.ui_lang {
                                UiLang::Zh if timed_v2 => format!(
                                    "🎉 本周完成！已盖章「{stamp_label}」。点击「进入下一周」继续。"
                                ),
                                UiLang::Zh => format!(
                                    "🎉 本章完成！已盖章「{stamp_label}」。点击「进入下一章」继续。"
                                ),
                                UiLang::Es if timed_v2 => format!(
                                    "🎉 ¡Semana completada! Sello «{stamp_label}». Pulsa «Ir a la semana siguiente»."
                                ),
                                UiLang::Es => format!(
                                    "🎉 ¡Capítulo completado! Sello «{stamp_label}». Pulsa «Ir al siguiente capítulo»."
                                ),
                            }
                        } else {
                            match app.ui_lang {
                                UiLang::Zh if timed_v2 => format!(
                                    "🎉 今天完成！已盖章「{stamp_label}」。点击「进入下一天」继续。"
                                ),
                                UiLang::Zh => format!(
                                    "🎉 本站完成！已盖章「{stamp_label}」。点击「进入下一站」继续。"
                                ),
                                UiLang::Es if timed_v2 => format!(
                                    "🎉 ¡Día completado! Sello «{stamp_label}». Pulsa «Ir al día siguiente»."
                                ),
                                UiLang::Es => format!(
                                    "🎉 ¡Estación completada! Sello «{stamp_label}». Pulsa «Ir a la siguiente estación»."
                                ),
                            }
                        }
                    } else if timed_v2 {
                        app.ui_lang
                            .text(
                                "🎉 今天任务已完成，可以进入下一天，也可以在今天更正标记。",
                                "🎉 Día completado. Puedes avanzar al día siguiente o corregir marcas aquí.",
                            )
                            .into()
                    } else {
                        app.ui_lang
                            .text(
                                "🎉 本站任务已完成，可以进入下一站，也可以在本站更正标记。",
                                "🎉 Estación completada. Puedes avanzar o corregir marcas aquí.",
                            )
                            .into()
                    };
                } else {
                    if !station_done {
                        app.study_plan.just_completed_station = None;
                    }
                    app.study_plan.notice = app
                        .ui_lang
                        .text(
                            "✓ 已记录本项进度，可随时取消标记或继续下一项。",
                            "✓ Progreso guardado; puedes desmarcar o seguir con el siguiente paso.",
                        )
                        .into();
                }
                cx.notify();
            }
            study_plan_ui::Command::SetBudget(mins) => {
                let Some(plan) = app.active_study_plan().cloned() else {
                    return Ok(());
                };
                // v2 routes are time-based: their task minutes are fixed at
                // creation, so legacy budget scaling must never apply.
                if plan.is_timed_v2() {
                    return Ok(());
                }
                let plan_id = plan.id;
                let updated = study_plan::store::update_visual(&app.lib, &plan_id, |v| {
                    v.daily_budget = mins.clamp(15, 120);
                })?;
                app.replace_study_plan(updated);
                app.study_plan.notice = match app.ui_lang {
                    UiLang::Zh => format!("⏱️ 今日预算已调为 {mins} 分钟"),
                    UiLang::Es => format!("⏱️ Tiempo diario ajustado a {mins} min"),
                };
                cx.notify();
            }
            study_plan_ui::Command::ToggleCreate(open) => {
                app.study_plan.creating = open;
                cx.notify();
            }
            study_plan_ui::Command::SelectTemplate(tpl) => {
                app.study_plan.draft.template = tpl;
                cx.notify();
            }
            study_plan_ui::Command::SetDraftMinutes(mins) => {
                app.study_plan.draft.daily_minutes = mins;
                let comma = matches!(app.ui_lang, UiLang::Es);
                app.set(
                    InputKey::PlanHours,
                    study_plan::format_daily_hours(mins, comma),
                    window,
                    cx,
                );
                cx.notify();
            }
            study_plan_ui::Command::ToggleSource(bit) => {
                let d = &mut app.study_plan.draft;
                match bit {
                    0 => d.include_video = !d.include_video,
                    1 => d.include_audio = !d.include_audio,
                    2 => d.include_flashcards = !d.include_flashcards,
                    3 => d.include_speaking = !d.include_speaking,
                    4 => d.include_writing = !d.include_writing,
                    5 => d.include_docs = !d.include_docs,
                    _ => {}
                }
                cx.notify();
            }
            study_plan_ui::Command::GenerateOffline => {
                let goal = app.draft_goal(cx).map_err(anyhow::Error::msg)?;
                let plan = study_plan::build_offline_plan(&app.lib, &goal)?;
                study_plan::store::save_plan(&app.lib, &plan)?;
                apply_created_plan(app, plan, cx);
            }
            study_plan_ui::Command::GenerateAi => {
                let goal = app.draft_goal(cx).map_err(anyhow::Error::msg)?;
                let label = app.ui_lang.text(
                    "正在用 AI 规划学习路线…",
                    "Planificando ruta de estudio con IA…",
                );
                app.begin(label, move |lib, cancel, _| {
                    let plan = study_plan::generate_ai_plan(&lib, &goal, &cancel, |_| {})?;
                    study_plan::store::save_plan(&lib, &plan)?;
                    Ok(Outcome::StudyPlanCreated(Box::new(plan)))
                });
                cx.notify();
            }
            study_plan_ui::Command::DeleteActive => {
                let Some((plan_id, plan_title)) = app
                    .active_study_plan()
                    .map(|p| (p.id.clone(), p.title.clone()))
                else {
                    return Ok(());
                };
                let ui = app.ui_lang;
                let title = ui.text("删除这条学习路线？", "¿Eliminar esta ruta de estudio?");
                let message = match ui {
                    UiLang::Zh => format!(
                        "将删除「{plan_title}」的路线与打卡进度，本机音视频、闪卡、口语和写作资料不受影响。"
                    ),
                    UiLang::Es => format!(
                        "Se eliminará la ruta «{plan_title}» y su progreso. Tus audios, vídeos, tarjetas y borradores locales permanecerán intactos."
                    ),
                };
                let view = cx.entity().downgrade();
                window.open_dialog(cx, move |dialog, window, _cx| {
                    let view = view.clone();
                    let plan_id = plan_id.clone();
                    dialog
                        .title(title)
                        .confirm()
                        .w((window.viewport_size().width - px(32.)).min(px(460.)))
                        .button_props(
                            DialogButtonProps::default()
                                .cancel_text(ui.text("取消", "Cancelar"))
                                .ok_text(ui.text("确认删除", "Eliminar")),
                        )
                        .child(div().text_sm().child(message.clone()))
                        .on_ok(move |_, _window, cx| {
                            let _ = view.update(cx, |this, cx| {
                                match study_plan::store::delete_plan(&this.lib, &plan_id) {
                                    Ok(()) => {
                                        this.study_plan.plans.retain(|p| p.id != plan_id);
                                        this.study_plan.selected_id =
                                            this.study_plan.plans.first().map(|p| p.id.clone());
                                        this.study_plan.chapter_idx = 0;
                                        this.study_plan.station_idx = 0;
                                        this.study_plan.just_completed_station = None;
                                        this.study_plan.edit_station = false;
                                        this.report_status(
                                            FeedbackKind::Info,
                                            this.ui_lang
                                                .text(
                                                    "已删除该学习路线",
                                                    "Ruta de estudio eliminada",
                                                )
                                                .into(),
                                        );
                                    }
                                    Err(error) => {
                                        this.report_status(
                                            FeedbackKind::Error,
                                            match this.ui_lang {
                                                UiLang::Zh => {
                                                    format!("删除学习路线失败：{error:#}")
                                                }
                                                UiLang::Es => {
                                                    format!(
                                                        "No se pudo eliminar la ruta de estudio: {error:#}"
                                                    )
                                                }
                                            },
                                        );
                                    }
                                }
                                cx.notify();
                            });
                            true
                        })
                });
            }
            study_plan_ui::Command::OpenRef(mref) => {
                open_material_ref(app, mref, window, cx)?;
            }
        }
        Ok(())
    }
}

impl Completed {
    pub(super) fn apply(
        self,
        app: &mut AppView,
        _context: &mut Completion,
        _window: &mut Window,
        cx: &mut Context<AppView>,
    ) {
        let Completed::Created(plan) = self;
        apply_created_plan(app, *plan, cx);
    }
}

fn apply_created_plan(app: &mut AppView, plan: StudyPlan, cx: &mut Context<AppView>) {
    app.study_plan.selected_id = Some(plan.id.clone());
    app.study_plan.chapter_idx = plan.active_chapter_index();
    app.study_plan.station_idx = plan.active_station_in_chapter(app.study_plan.chapter_idx);
    app.study_plan.just_completed_station = None;
    app.study_plan.edit_station = false;
    app.study_plan.creating = false;
    app.study_plan.notice = app
        .ui_lang
        .text(
            "新路线已准备好，打开当前站的下一项任务即可开始。",
            "La ruta está lista; abre el siguiente paso de la estación actual.",
        )
        .into();
    app.replace_study_plan(plan);
    app.report_status(
        FeedbackKind::Info,
        app.ui_lang
            .text("学习路线已生成", "Ruta de estudio generada")
            .into(),
    );
    cx.notify();
}

fn open_material_ref(
    app: &mut AppView,
    mref: MaterialRef,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> Result<()> {
    match mref {
        MaterialRef::Video(id) => {
            app.handle(Action::Page("video".into()), window, cx);
            if app.video.collection.items.iter().any(|v| v.id == id) {
                app.handle(Action::VideoSelect(id), window, cx);
            } else {
                app.report_status(
                    FeedbackKind::Error,
                    app.ui_lang
                        .text(
                            "该视频已不在收藏中，已为你打开视频页",
                            "El vídeo ya no está en la colección; se abrió la página de vídeo.",
                        )
                        .into(),
                );
            }
        }
        MaterialRef::Audio(id) => {
            app.handle(Action::Page("listening".into()), window, cx);
            if let Some(row) = app.audio.audios.iter().find(|a| text(a, "id") == id) {
                let practice_id = text(row, "practice_id");
                if !practice_id.is_empty() && app.audio.practice_id != practice_id {
                    app.handle(Action::AudioPractice(practice_id), window, cx);
                }
                app.handle(Action::Audio(id), window, cx);
            } else {
                app.report_status(
                    FeedbackKind::Error,
                    app.ui_lang
                        .text(
                            "该音频已移除，已为你打开音频学习页",
                            "El audio ya no existe; se abrió la página de audio.",
                        )
                        .into(),
                );
            }
        }
        MaterialRef::Practice(id) => {
            app.handle(Action::Page("listening".into()), window, cx);
            app.handle(Action::AudioPractice(id), window, cx);
        }
        MaterialRef::Flashcard(filter) => {
            app.handle(Action::Page("flashcard".into()), window, cx);
            app.due = true;
            let _ = app.lib.set_setting("flashcard_due", "true");
            if !filter.is_empty() && app.card_filter != filter {
                app.card_filter = filter.clone();
                let _ = app.lib.set_setting("flashcard_filter", &filter);
            }
            // A study-plan station opens the material at its first card; the
            // saved browsing place must not override that explicit start.
            app.restore_flashcard_position = false;
            app.index = 0;
            app.revealed = false;
            app.refresh();
        }
        MaterialRef::SpeakingGroup(id) => {
            app.handle(Action::Page("speaking".into()), window, cx);
            if !app.select_speaking_group_by_id(&id, window, cx) {
                app.report_status(
                    FeedbackKind::Error,
                    app.ui_lang
                        .text(
                            "该口语分组已移除，已为你打开口语页",
                            "El grupo de expresión oral ya no existe; se abrió la página de habla.",
                        )
                        .into(),
                );
            }
        }
        MaterialRef::Writing(id) => {
            app.handle(Action::Page("writing".into()), window, cx);
            let found = app
                .writing
                .clone()
                .is_some_and(|view| view.update(cx, |w, cx| w.select_entry_by_id(&id, window, cx)));
            if !found {
                app.report_status(
                    FeedbackKind::Error,
                    app.ui_lang
                        .text(
                            "该写作练习已移除，已为你打开写作页",
                            "La práctica de escritura ya no existe; se abrió la página de escritura.",
                        )
                        .into(),
                );
            }
        }
        MaterialRef::Document(file_name) => {
            app.handle(Action::Page("pdf".into()), window, cx);
            let is_single_normal_name = !file_name.is_empty()
                && !file_name.contains('/')
                && !file_name.contains('\\')
                && Path::new(&file_name)
                    .components()
                    .eq([std::path::Component::Normal(std::ffi::OsStr::new(
                        &file_name,
                    ))]);
            let docs_dir = app.lib.root.join("documents");
            let candidate = docs_dir.join(&file_name);
            let safe_path = if is_single_normal_name && candidate.is_file() {
                match (
                    std::fs::canonicalize(&docs_dir),
                    std::fs::canonicalize(&candidate),
                ) {
                    (Ok(root_canon), Ok(file_canon)) if file_canon.starts_with(&root_canon) => {
                        Some(candidate)
                    }
                    _ => None,
                }
            } else {
                None
            };
            if let Some(path) = safe_path {
                app.handle(Action::PdfOpen(path), window, cx);
            } else {
                app.report_status(
                    FeedbackKind::Error,
                    app.ui_lang
                        .text(
                            "该文档文件不存在或路径无效，已为你打开文档阅读页",
                            "El documento no existe o la ruta no es válida; se abrió la página de lectura.",
                        )
                        .into(),
                );
            }
        }
    }
    Ok(())
}

impl AppView {
    pub(super) fn replace_study_plan(&mut self, plan: StudyPlan) {
        if let Some(slot) = self.study_plan.plans.iter_mut().find(|p| p.id == plan.id) {
            *slot = plan;
        } else {
            self.study_plan.plans.insert(0, plan);
        }
    }
}
