//! Shell commands own their action effects and execution.
use super::*;
pub(super) enum Command {
    Page(String),
    NavigateBack,
    NavigateForward,
    Pick(String),
    Navigation,
    FloatingWindow,
    Refresh,
    ManageLocalMedia(local_media_ui::ManageTarget),
    FocusNotesAll,
    StatsRange(u8),
    StatsTrend(u8),
    StatsDay(String),
    StatsSection(u8),
    BrowserUsageEnabled(bool),
    BrowserUsageClear,
    Shortcuts,
}
impl Command {
    pub(super) fn effects(&self, app: &AppView) -> Effects {
        Effects {
            leave_video_sentence: match self {
                Command::Pick(kind) => {
                    kind != "video"
                        && !(kind.starts_with("video-subtitle")
                            && app.video.pending_start.is_some())
                }
                _ => false,
            },
            refresh_data: matches!(self, Command::Refresh),
            refresh_chat: matches!(self, Command::Refresh),
            ..Effects::default()
        }
    }
    pub(super) fn execute(
        self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        match self {
            Command::Page(page) => navigate(app, page, true, window, cx)?,

            Command::NavigateBack => {
                let Some(entry) = app.nav_history.pop() else {
                    return Ok(());
                };
                if !app.page.is_empty() && app.page != entry.page {
                    let current = capture_nav_entry(app);
                    push_nav_entry(&mut app.nav_forward, current);
                }
                navigate(app, entry.page.clone(), false, window, cx)?;
                if entry.page == "flashcard" {
                    if let Some(card_id) = entry.card_id {
                        app.pending_card_focus = Some(card_id);
                    }
                    if entry.card_delete_confirm {
                        app.card_delete_confirm = true;
                    }
                }
            }

            Command::NavigateForward => {
                let Some(entry) = app.nav_forward.pop() else {
                    return Ok(());
                };
                if !app.page.is_empty() && app.page != entry.page {
                    let current = capture_nav_entry(app);
                    push_nav_entry(&mut app.nav_history, current);
                }
                navigate(app, entry.page.clone(), false, window, cx)?;
                if entry.page == "flashcard" {
                    if let Some(card_id) = entry.card_id {
                        app.pending_card_focus = Some(card_id);
                    }
                    if entry.card_delete_confirm {
                        app.card_delete_confirm = true;
                    }
                }
            }

            Command::Refresh => {
                app.refresh();
            }

            Command::ManageLocalMedia(target) => {
                app.open_local_media_manager(target, window, cx)?
            }

            Command::FocusNotesAll => open_focus_notes(app, window, cx)?,

            Command::Shortcuts => app.show_shortcuts(window, cx),

            Command::StatsRange(range) => {
                ensure!(range <= 3, "统计范围无效");
                app.stats.range = range;
                cx.notify();
            }

            Command::StatsTrend(metric) => {
                ensure!(metric <= 3, "统计指标无效");
                app.stats.trend = metric;
                cx.notify();
            }

            Command::StatsDay(day) => {
                if !day.is_empty() {
                    let parsed = chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d")
                        .map_err(|_| anyhow::anyhow!("统计日期无效"))?;
                    ensure!(
                        parsed <= clarora_gpui::data::current_study_date(),
                        "不能查看未来的学习日"
                    );
                }
                app.stats.day = day;
                app.stats.hour = None;
                app.stats.focus_block = None;
                app.stats.calendar_keyboard = None;
                cx.notify();
            }

            Command::StatsSection(section) => {
                ensure!(section < 4, "统计分区无效");
                let index = section as usize;
                app.stats.sections[index] = !app.stats.sections[index];
                cx.notify();
            }

            Command::BrowserUsageEnabled(enabled) => {
                app.browser_usage.set_enabled(&app.lib, enabled)?;
                app.browser_usage_activity.set_active(enabled);
                let ui = app.ui_lang;
                app.report_status(
                    FeedbackKind::Info,
                    ui.text(
                        if enabled {
                            "已开启 Chrome 使用时长记录"
                        } else {
                            "已暂停 Chrome 使用时长记录，历史数据保留"
                        },
                        if enabled {
                            "Registro de uso de Chrome activado"
                        } else {
                            "Registro de uso de Chrome en pausa; se conservan los datos"
                        },
                    )
                    .to_string(),
                );
                cx.notify();
            }

            Command::BrowserUsageClear => {
                let ui = app.ui_lang;
                let view = cx.entity().downgrade();
                window.open_alert_dialog(cx, move |dialog, window, cx| {
                    let view = view.clone();
                    dialog
                        .title(ui.text(
                            "清除 Chrome 使用记录？",
                            "¿Borrar el historial de uso de Chrome?",
                        ))
                        .confirm()
                        .w((window.viewport_size().width - px(32.)).min(px(480.)))
                        .button_props(
                            DialogButtonProps::default()
                                .cancel_text(ui.text("取消", "Cancelar"))
                                .ok_text(ui.text("确认清除", "Borrar"))
                                .ok_variant(ButtonVariant::Danger),
                        )
                        .child(div().text_sm().text_color(cx.theme().muted_foreground).child(ui.text(
                            "将删除本机保存的所有每日 Chrome 使用时长，无法恢复。学习统计、专注记录和其他资料不会受影响。",
                            "Se borrarán todos los totales diarios de uso de Chrome guardados en este equipo y no se podrán recuperar. Tus estadísticas de estudio, sesiones de enfoque y demás datos no se modifican.",
                        )))
                        .on_ok(move |_, _window, cx| {
                            let _ = view.update(cx, |this, cx| {
                                match this.browser_usage.clear(&this.lib) {
                                    Ok(()) => this.report_status(
                                        FeedbackKind::Info,
                                        ui.text(
                                            "已清除 Chrome 使用记录",
                                            "Historial de uso de Chrome borrado",
                                        )
                                        .to_string(),
                                    ),
                                    Err(error) => this.report_status(
                                        FeedbackKind::Error,
                                        match ui {
                                            UiLang::Zh => {
                                                format!("清除 Chrome 使用记录失败：{error:#}")
                                            }
                                            UiLang::Es => format!(
                                                "No se pudo borrar el historial de uso de Chrome: {error:#}"
                                            ),
                                        },
                                    ),
                                }
                                cx.notify();
                            });
                            true
                        })
                });
            }

            Command::Pick(kind) => {
                if kind == "backup" {
                    let picker = cx.prompt_for_new_path(&app.lib.root, Some("clarora-library.zip"));
                    let scope = app.settings.backup_scope;
                    cx.spawn(async move |this, cx| {
                        if let Ok(Ok(Some(path))) = picker.await {
                            let _ = this.update(cx, |this, cx| {
                                this.begin("正在备份资料…", move |lib, cancel, _| {
                                    backup::export_local_scope(&lib, &path, scope, &cancel)?;
                                    Ok(Outcome::Message("已导出资料与附件".into()))
                                });
                                cx.notify();
                            });
                        }
                    })
                    .detach();
                } else {
                    app.pick(&kind, window, cx);
                }
            }

            Command::Navigation => {
                let open = !app.navigation_open;
                app.lib
                    .set_setting("navigation_open", if open { "true" } else { "false" })?;
                let from = app.navigation_progress();
                app.navigation_open = open;
                app.navigation_motion = Some((Instant::now(), from));
            }

            Command::FloatingWindow => app.toggle_floating_window(window, cx),
        }
        Ok(())
    }
}

/// Close the floating ideas panel and show the complete history in Meditation
/// (where `focus_training` renders the full focus notes list).
/// Navigating records history, so the global back shortcut returns in one step.
pub(super) fn open_focus_notes(
    app: &mut AppView,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> Result<()> {
    app.focus_note_open = false;
    app.focus_note_preview = None;
    navigate(app, "meditation".into(), true, window, cx)
}

pub(super) fn capture_nav_entry(app: &AppView) -> app_state::NavHistoryEntry {
    let page = app.page.clone();
    app_state::NavHistoryEntry {
        card_id: (page == "flashcard")
            .then(|| app.current_card().map(|card| card.id))
            .flatten(),
        card_delete_confirm: page == "flashcard" && app.card_delete_confirm,
        page,
    }
}

pub(super) fn push_nav_entry(
    stack: &mut Vec<app_state::NavHistoryEntry>,
    entry: app_state::NavHistoryEntry,
) {
    if stack.last().is_some_and(|last| last.page == entry.page) {
        if let Some(last) = stack.last_mut() {
            *last = entry;
        }
    } else {
        stack.push(entry);
        if stack.len() > app_state::NAV_HISTORY_LIMIT {
            stack.remove(0);
        }
    }
}

/// Keep fallible saves before releasing the current learning session.
pub(crate) fn navigate(
    app: &mut AppView,
    page: String,
    record_history: bool,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> Result<()> {
    // Remember the current card before leaving or re-entering the flashcard
    // stage. The helper ignores stale card lists from other pages.
    if app.page == "flashcard" {
        app.save_flashcard_position()?;
    }
    sentences::leave(app, &page);
    app.subtitle_text.borrow_mut().clear();
    app.dictionary.close_lookup();
    if app.page == "writing" {
        app.flush_writing(cx)?;
    }
    if app.page == "speaking" {
        app.flush_speaking_draft(cx)?;
    }
    audio::prepare_leave(app);
    let previous = app.page.clone();
    if previous == "skills" && page != "skills" {
        app.learning_skill_leave_page();
    }
    if record_history && !previous.is_empty() && previous != page {
        let entry = capture_nav_entry(app);
        push_nav_entry(&mut app.nav_history, entry);
        app.nav_forward.clear();
    }
    library::leave(app);
    app.save_media_position();
    app.save_video_progress();
    audio::leave(app, &page);
    video::leave(app, &page);
    tasks::leave(app);
    media::leave(app, previous != page);
    app.page = page;
    app.telemetry_page_changed(window);
    if matches!(app.page.as_str(), "plan" | "stats") {
        app.plan_stats_tab = app.page.clone();
    }
    if previous != app.page {
        app.grade_undo = None;
        app.review_session.reset();
        app.learning_skills.open_word_popover = None;
    }
    if app.page == "skills" {
        app.reload_learning_skills();
        app.learning_skill_page_entered(cx);
    }
    if !matches!(app.page.as_str(), "flashcard" | "discover") {
        app.card_delete_confirm = false;
    }
    if app.page != "flashcard" {
        app.pending_card_focus = None;
        app.restore_flashcard_position = false;
    }
    if app.page == "speaking" {
        app.reload_speaking_questions(window, cx)?;
    }
    if app.page == "writing"
        && let Some(view) = &app.writing
    {
        view.update(cx, |view, cx| view.reload(cx))?;
    }
    library::enter(app)?;
    app.page_scroll.set_offset(point(px(0.), px(0.)));
    if app.page == "discover" {
        app.card_filter = "all".into();
    } else if matches!(app.page.as_str(), "flashcard" | "saved") {
        // Discover temporarily uses the shared card stage with all content.
        // Restore the user's persisted card scope when coming back.
        let restored_filter = app
            .lib
            .setting("flashcard_filter")
            .ok()
            .filter(|value| {
                matches!(
                    value.as_str(),
                    "all" | "word" | "sentence" | "clip" | "video" | "ai"
                )
            })
            .unwrap_or_else(|| "all".into());
        let restored_due = app
            .lib
            .setting("flashcard_due")
            .map(|value| value != "false")
            .unwrap_or(true);
        if restored_filter != app.card_filter || restored_due != app.due {
            app.pending_card_focus = None;
        }
        app.card_filter = restored_filter;
        app.due = restored_due;
    }
    app.focus.focus(window, cx);
    if app.page == "sentences" {
        app.inputs[crate::InputKey::SentenceQuery].update(cx, |input, cx| input.focus(window, cx));
    }
    app.revealed = false;
    app.history.clear();
    if app.page == "flashcard" {
        // Wait for the matching snapshot, then restore the saved card and play
        // it; never play card zero from a half-updated scope.
        app.restore_flashcard_position = true;
        app.loads.play_pending = true;
    } else {
        app.index = 0;
    }
    app.lib.set_setting("last_page", &app.page)?;
    app.refresh();
    if app.page == "settings" {
        app.maybe_refresh_chatgpt_models();
    }
    if app.page != "flashcard" {
        cards::enter(app);
    }
    if app.page != previous {
        audio::enter(app);
        video::enter(app);
    }
    reading::enter(app);
    // Cross-page navigation must not carry the previous page's automatic
    // full-text background into the new learning material.
    if app.page != previous {
        app.refresh_auto_background_after_navigation(cx)?;
    }
    Ok(())
}
