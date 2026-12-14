//! Shell commands own their action effects and execution.
use super::*;
pub(super) enum Command {
    Page(String),
    NavigateBack,
    Pick(String),
    Navigation,
    FloatingWindow,
    Refresh,
    ManageLocalMedia(local_media_ui::ManageTarget),
    FocusNotesAll,
    StatsRange(u8),
    StatsDay(String),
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

            Command::StatsDay(day) => {
                if !day.is_empty() {
                    ensure!(
                        chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d").is_ok(),
                        "统计日期无效"
                    );
                }
                app.stats.day = day;
                app.stats.hour = None;
                cx.notify();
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

/// Keep fallible saves before releasing the current learning session.
fn navigate(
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
    if app.page == "writing" {
        app.flush_writing(cx)?;
    }
    if app.page == "speaking" {
        app.flush_speaking_draft(cx)?;
    }
    audio::prepare_leave(app);
    let previous = app.page.clone();
    if record_history && !previous.is_empty() && previous != page {
        let entry = app_state::NavHistoryEntry {
            card_id: (previous == "flashcard")
                .then(|| app.current_card().map(|card| card.id))
                .flatten(),
            card_delete_confirm: previous == "flashcard" && app.card_delete_confirm,
            page: previous.clone(),
        };
        if app
            .nav_history
            .last()
            .is_some_and(|last| last.page == previous)
        {
            if let Some(last) = app.nav_history.last_mut() {
                *last = entry;
            }
        } else {
            app.nav_history.push(entry);
            if app.nav_history.len() > app_state::NAV_HISTORY_LIMIT {
                app.nav_history.remove(0);
            }
        }
    }
    library::leave(app);
    app.save_media_position();
    app.save_video_progress();
    audio::leave(app, &page);
    video::leave(app, &page);
    tasks::leave(app);
    media::leave(app, previous != page);
    app.page = page;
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
    app.focus.focus(window);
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
