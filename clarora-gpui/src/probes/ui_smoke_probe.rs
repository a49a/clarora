//! Hidden-window Windows UI smoke: real GPUI window, AppView navigation and assistant.
//! This intentionally avoids macOS-only native pointer events; it is a startup and
//! handler smoke, not mouse/keyboard/visual acceptance.
use crate::*;
use clarora_gpui::assistant::{Reference, ReferenceKind};
use std::io::Cursor;

const PAGES: &[&str] = &[
    "flashcard",
    "listening",
    "video",
    "pdf",
    "settings",
    "stats",
];

pub(crate) fn prepare(out: &Path) -> Result<Library> {
    fs::create_dir_all(out)?;
    let lib = Library::open(out.join("library"))?;
    lib.put(
        "sentence_cards",
        json!({
            "id": "ui-smoke-card",
            "text": "A short smoke-test sentence.",
            "translation": "一句冒烟测试文本。",
            "notes": ""
        }),
    )?;
    lib.set_setting("last_page", "flashcard")?;
    let plan = clarora_gpui::study_plan::build_offline_plan(
        &lib,
        &clarora_gpui::study_plan::PlanGoal::default(),
    )?;
    clarora_gpui::study_plan::store::save_plan(&lib, &plan)?;
    let now = clarora_gpui::focus_timer::now_ms() as i64;
    let mut db = lib.db()?;
    let tx = db.transaction()?;
    tx.execute(
        "INSERT INTO focus_sessions(id,ended_ms,goal_ms,actual_ms,distractions,review_pending) VALUES('ui-smoke-round',?,?,?,0,0)",
        rusqlite::params![now - 10 * 60_000, 25 * 60_000, 20 * 60_000],
    )?;
    tx.execute(
        "INSERT INTO focus_segments(id,round_id,kind,started_ms,ended_ms,checkpoint_ms) VALUES('ui-smoke-focus','ui-smoke-round','focus',?,?,?)",
        rusqlite::params![now - 30 * 60_000, now - 10 * 60_000, now - 10 * 60_000],
    )?;
    tx.execute(
        "INSERT INTO focus_segments(id,round_id,kind,started_ms,ended_ms,checkpoint_ms) VALUES('ui-smoke-pause','ui-smoke-round','pause',?,?,?)",
        rusqlite::params![now - 20 * 60_000, now - 15 * 60_000, now - 15 * 60_000],
    )?;
    tx.execute(
        "INSERT INTO focus_sessions(id,ended_ms,goal_ms,actual_ms,distractions,review_pending) VALUES('ui-smoke-legacy-round',?,?,?,0,0)",
        rusqlite::params![now - 60 * 60_000, 25 * 60_000, 12 * 60_000],
    )?;
    tx.commit()?;
    // A note with an image so the preview command path is exercised with a real
    // library-relative media file.
    let image = {
        let image = image::RgbaImage::from_pixel(8, 8, image::Rgba([40, 120, 200, 255]));
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png)?;
        focus_notes::PreparedImage::from_bytes(png.into_inner())?
    };
    focus_notes::save_with_images(&lib, "UI smoke 图片想法", &[image], now as u64)?;
    Ok(lib)
}

pub(crate) struct Probe {
    out: PathBuf,
    started: Instant,
    stage: usize,
    cases: Vec<Value>,
    page_index: usize,
    viewport: Option<(f32, f32)>,
    finished: bool,
}
impl Probe {
    pub(crate) fn new(out: &Path) -> Self {
        Self {
            out: out.to_path_buf(),
            started: Instant::now(),
            stage: 0,
            cases: vec![],
            page_index: 0,
            viewport: None,
            finished: false,
        }
    }
    fn report(&self, passed: Option<bool>, error: Option<String>) -> Result<()> {
        fs::write(
            self.out.join("ui-smoke-report.json"),
            serde_json::to_vec_pretty(&json!({
                "passed": passed,
                "error": error,
                "stage": self.stage,
                "elapsed_ms": self.started.elapsed().as_millis(),
                "cases": self.cases,
                "hidden_window": true,
                "actual_window": true,
                "viewport": self.viewport.map(|(width, height)| json!({"width": width, "height": height})),
                "mouse_keyboard_visual_verified": false,
                "independent_review": false
            }))?,
        )?;
        Ok(())
    }
    fn note(&mut self, name: &str, app: &AppView) -> Result<()> {
        self.cases.push(json!({
            "case": name,
            "passed": true,
            "elapsed_ms": self.started.elapsed().as_millis(),
            "page": app.page
        }));
        self.report(None, None)
    }
    fn advance(&mut self) {
        self.stage += 1;
    }
    fn step(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        ensure!(
            self.started.elapsed() < Duration::from_secs(60),
            "UI smoke timeout at stage {}",
            self.stage
        );
        match self.stage {
            0 => {
                if !app.cards_ready() {
                    return Ok(false);
                }
                let size = window.viewport_size();
                ensure!(
                    size.width > px(0.) && size.height > px(0.),
                    "UI smoke window has no viewport"
                );
                self.viewport = Some((f32::from(size.width), f32::from(size.height)));
                self.note(
                    "hidden GPUI window created and first AppView frame rendered",
                    app,
                )?;
                self.advance();
            }
            1 => {
                if self.page_index >= PAGES.len() {
                    self.advance();
                    return Ok(false);
                }
                let target = PAGES[self.page_index];
                app.handle(Action::Page(target.into()), window, cx);
                ensure!(app.page == target, "page navigation failed: {target}");
                self.note(&format!("navigate to {target}"), app)?;
                self.page_index += 1;
                if self.page_index == PAGES.len() {
                    self.advance();
                }
            }
            2 => {
                app.open_assistant(window, cx);
                ensure!(app.assistant_open, "assistant did not open");
                self.note("assistant opens", app)?;
                app.assistant_open = false;
                app.lib.set_setting("assistant_open", "false")?;
                cx.notify();
                self.note("assistant closes", app)?;
                self.advance();
            }
            3 => {
                app.handle(Action::Page("flashcard".into()), window, cx);
                ensure!(app.page == "flashcard", "return to flashcard failed");
                self.note("return to flashcard", app)?;
                self.advance();
            }
            4 => {
                app.handle(Action::Page("settings".into()), window, cx);
                ensure!(
                    app.ui_lang == UiLang::Zh,
                    "new library should default to Chinese"
                );
                app.handle(Action::UiLanguage("es".into()), window, cx);
                let reopened = Library::open(app.lib.root.clone())?;
                ensure!(
                    app.ui_lang == UiLang::Es && UiLang::from_library(&reopened) == UiLang::Es,
                    "Spanish UI setting did not apply immediately and persist"
                );
                self.note("Spanish interface applies and persists", app)?;
                for code in ["es-ES", "es-es", "ES"] {
                    app.lib
                        .set_setting(clarora_gpui::ui_language::SETTING, code)?;
                    ensure!(
                        UiLang::from_library(&reopened) == UiLang::Es,
                        "Spanish interface setting was not recognized: {code}"
                    );
                }
                app.lib
                    .set_setting(clarora_gpui::ui_language::SETTING, "es")?;
                self.note("Spanish interface locale variants load", app)?;
                self.advance();
            }
            5 => {
                app.handle(Action::Page("video".into()), window, cx);
                ensure!(
                    app.page == "video" && app.ui_lang == UiLang::Es,
                    "language lost during navigation"
                );
                self.note("navigate to video in Spanish", app)?;
                self.advance();
            }
            6 => {
                app.handle(Action::Page("settings".into()), window, cx);
                app.handle(Action::UiLanguage("zh".into()), window, cx);
                let reopened = Library::open(app.lib.root.clone())?;
                ensure!(
                    app.ui_lang == UiLang::Zh && UiLang::from_library(&reopened) == UiLang::Zh,
                    "Chinese interface did not restore immediately and persist"
                );
                self.note("Chinese interface restores and persists", app)?;
                self.advance();
            }
            7 => {
                // Regression: an automatic audio background must never be sent
                // after switching to video learning.
                app.handle(Action::Page("listening".into()), window, cx);
                app.set(crate::InputKey::Question, "", window, cx);
                app.audio.current_id = "ui-smoke-audio".into();
                app.audio.cues = vec![Cue {
                    track: None,
                    start: 0.,
                    end: 1.,
                    text: "Audio only sentence.".into(),
                }];
                app.assistant.references.clear();
                app.assistant.auto_background = false;
                app.assistant.pending_auto_background = false;
                app.assistant.draft_initialized = false;
                app.handle(Action::Assistant, window, cx);
                ensure!(
                    app.assistant_open
                        && app.assistant.auto_background
                        && app.assistant.references.len() == 1
                        && app.assistant.references[0].kind == ReferenceKind::TranscriptBackground
                        && app.assistant.references[0].source.as_deref()
                            == Some("audio:ui-smoke-audio"),
                    "audio learning did not attach its automatic background: {:?}",
                    app.assistant.references
                );
                app.handle(Action::Page("video".into()), window, cx);
                ensure!(
                    app.page == "video"
                        && app.assistant.references.is_empty()
                        && !app.assistant.auto_background
                        && app.assistant.pending_auto_background,
                    "cross-page navigation kept the previous audio background: {:?}",
                    app.assistant.references
                );
                app.video.set_cues(vec![Cue {
                    track: None,
                    start: 0.,
                    end: 1.,
                    text: "Video only sentence.".into(),
                }]);
                app.refresh_auto_background(cx)?;
                ensure!(
                    app.assistant.references.len() == 1
                        && app.assistant.references[0].kind == ReferenceKind::TranscriptBackground
                        && app.assistant.references[0]
                            .source
                            .as_deref()
                            .is_some_and(|source| {
                                source.starts_with("video:") || source.starts_with("video-file:")
                            })
                        && app.assistant.auto_background
                        && !app.assistant.pending_auto_background,
                    "video cues did not replace the automatic background: {:?}",
                    app.assistant.references
                );
                self.note(
                    "audio→video replaces the automatic background after cues load",
                    app,
                )?;
                // An explicit selection and an unsent question draft survive
                // page switches unchanged.
                let explicit = Reference {
                    text: "Video selection.".into(),
                    kind: ReferenceKind::SelectedSubtitle,
                    source: Some("video:ui-smoke".into()),
                    revision: Some("ui-smoke-revision".into()),
                };
                app.set(crate::InputKey::Question, "keep my draft", window, cx);
                app.assistant.references = vec![explicit.clone()];
                app.assistant.auto_background = false;
                app.assistant.pending_auto_background = false;
                app.handle(Action::Page("listening".into()), window, cx);
                ensure!(
                    app.assistant.references == vec![explicit.clone()],
                    "cross-page navigation dropped an explicit selection or unsent draft"
                );
                app.set(crate::InputKey::Question, "", window, cx);
                app.handle(Action::Page("video".into()), window, cx);
                ensure!(
                    app.assistant.references == vec![explicit],
                    "an explicit selection was dropped when the question draft was empty"
                );
                self.note("explicit selection survives cross-page navigation", app)?;
                app.assistant.references.clear();
                app.assistant.auto_background = false;
                app.assistant.pending_auto_background = false;
                app.assistant.draft_initialized = true;
                app.persist_assistant_references()?;
                self.advance();
            }
            8 => {
                app.handle(Action::Page("plan".into()), window, cx);
                app.reload_study_plans();
                let plan = app
                    .active_study_plan()
                    .cloned()
                    .context("UI smoke fixture is missing its study plan")?;
                let chapter_idx = app.study_plan.chapter_idx;
                let station_idx = app.study_plan.station_idx;
                let item_id = plan
                    .chapters
                    .get(chapter_idx)
                    .and_then(|chapter| chapter.stations.get(station_idx))
                    .and_then(|station| station.next_undone())
                    .map(|item| item.id.clone())
                    .context("UI smoke study plan has no next task")?;
                app.handle(
                    Action::StudyPlan(crate::study_plan_ui::Command::ToggleItem(item_id)),
                    window,
                    cx,
                );
                ensure!(
                    app.study_plan.chapter_idx == chapter_idx
                        && app.study_plan.station_idx == station_idx,
                    "manual completion moved away before the next-station action was visible"
                );
                let saved = clarora_gpui::study_plan::store::list_plans(&app.lib)?
                    .into_iter()
                    .find(|saved| saved.id == plan.id)
                    .context("UI smoke study plan disappeared")?;
                ensure!(
                    saved
                        .chapters
                        .get(chapter_idx)
                        .and_then(|chapter| chapter.stations.get(station_idx))
                        .is_some_and(|station| station.done_count() == 1),
                    "manual completion was not persisted"
                );
                app.handle(Action::Page("listening".into()), window, cx);
                app.handle(Action::Page("plan".into()), window, cx);
                ensure!(
                    app.page == "plan"
                        && app.study_plan.chapter_idx == chapter_idx
                        && app.study_plan.station_idx == station_idx,
                    "returning from material did not reopen the same station"
                );
                let next = (station_idx + 1).min(
                    plan.chapters
                        .get(chapter_idx)
                        .map(|chapter| chapter.stations.len().saturating_sub(1))
                        .unwrap_or(0),
                );
                app.handle(
                    Action::StudyPlan(crate::study_plan_ui::Command::SelectStation(next)),
                    window,
                    cx,
                );
                ensure!(
                    app.study_plan.station_idx == next,
                    "continuing to the next station did not update navigation"
                );
                self.note("study roadmap keeps selection and continues", app)?;
                self.advance();
            }
            9 => {
                // The full-size preview keeps the stored path (so copy works)
                // and closing it clears the overlay.
                app.handle(Action::Page("stats".into()), window, cx);
                let stored = app
                    .focus_notes
                    .iter()
                    .find_map(|note| note.images.first().cloned())
                    .context("UI smoke fixture is missing a focus-note image")?;
                app.handle(Action::FocusNotePreview(stored.clone()), window, cx);
                ensure!(
                    app.focus_note_preview
                        .as_ref()
                        .is_some_and(|preview| preview.stored == stored),
                    "focus note preview did not keep its stored image path"
                );
                app.handle(Action::FocusNotePreviewClose, window, cx);
                ensure!(
                    app.focus_note_preview.is_none(),
                    "focus note preview did not close"
                );
                self.note("focus note preview keeps its path and closes", app)?;
                self.advance();
            }
            10 => {
                // Controlled hops after the previous stages already filled the
                // stack. Back must be a silent no-op when nothing is recorded.
                app.nav_history.clear();
                app.nav_forward.clear();
                let origin = app.page.clone();
                app.handle(Action::NavigateBack, window, cx);
                ensure!(
                    app.page == origin && app.nav_history.is_empty() && app.nav_forward.is_empty(),
                    "back with an empty history must not change the page"
                );

                // Re-selecting the current page is not a hop.
                app.handle(Action::Page(origin.clone()), window, cx);
                ensure!(
                    app.nav_history.is_empty() && app.nav_forward.is_empty(),
                    "same-page navigation pushed a history entry"
                );

                let first = if origin == "settings" {
                    "stats"
                } else {
                    "settings"
                };
                let second = if origin == "plan" || first == "plan" {
                    "stats"
                } else {
                    "plan"
                };
                app.handle(Action::Page(first.into()), window, cx);
                ensure!(
                    app.page == first
                        && app.nav_history.len() == 1
                        && app.nav_history[0].page == origin
                        && app.nav_forward.is_empty(),
                    "leaving a page did not push it: {:?}",
                    app.nav_history
                );
                // Staying on the same page never duplicates the entry.
                app.handle(Action::Page(first.into()), window, cx);
                ensure!(
                    app.nav_history.len() == 1,
                    "navigating to the current page duplicated history"
                );
                app.handle(Action::Page(second.into()), window, cx);
                ensure!(
                    app.page == second
                        && app.nav_history.len() == 2
                        && app.nav_history[0].page == origin
                        && app.nav_history[1].page == first
                        && app.nav_forward.is_empty(),
                    "multi-hop history is out of order: {:?}",
                    app.nav_history
                );

                // Going back pops the entry instead of recording a new hop.
                app.handle(Action::NavigateBack, window, cx);
                ensure!(
                    app.page == first
                        && app.nav_history.len() == 1
                        && app.nav_history[0].page == origin
                        && app.nav_forward.len() == 1
                        && app.nav_forward[0].page == second,
                    "back did not return to the previous page or record forward: {:?}",
                    app.nav_history
                );
                app.handle(Action::NavigateForward, window, cx);
                ensure!(
                    app.page == second
                        && app.nav_history.len() == 2
                        && app.nav_history[0].page == origin
                        && app.nav_history[1].page == first
                        && app.nav_forward.is_empty(),
                    "forward did not restore the page and back history: {:?}",
                    app.nav_history
                );
                app.handle(Action::NavigateBack, window, cx);
                app.handle(Action::NavigateBack, window, cx);
                ensure!(
                    app.page == origin
                        && app.nav_history.is_empty()
                        && app.nav_forward.len() == 2
                        && app.nav_forward[0].page == second
                        && app.nav_forward[1].page == first,
                    "second back did not reach the origin page"
                );
                app.handle(Action::NavigateBack, window, cx);
                ensure!(
                    app.page == origin && app.nav_history.is_empty() && app.nav_forward.len() == 2,
                    "back exhausted the history unexpectedly"
                );
                app.handle(Action::Page(first.into()), window, cx);
                ensure!(
                    app.page == first
                        && app.nav_history.len() == 1
                        && app.nav_history[0].page == origin
                        && app.nav_forward.is_empty(),
                    "normal navigation did not clear forward history"
                );

                self.note(
                    "global back/forward stack records hops, ignores same-page, restores forward history, and clears it on new hops",
                    app,
                )?;
                self.advance();
            }
            _ => {
                self.report(Some(true), None)?;
                self.finished = true;
                return Ok(true);
            }
        }
        Ok(false)
    }
}
impl diagnostics::Probe for Probe {
    fn tick(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        self.step(app, window, cx)
    }
    fn failed(&mut self, error: String) -> Result<()> {
        self.report(Some(false), Some(error))
    }
    fn completed(&mut self) -> Result<()> {
        ensure!(self.finished, "UI smoke finished without a passing report");
        Ok(())
    }
}
