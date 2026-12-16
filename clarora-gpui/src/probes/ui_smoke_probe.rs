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
    let video_clip_path = lib.root.join("media").join("ui-smoke-clip.mp4");
    fs::create_dir_all(lib.root.join("media"))?;
    fs::write(&video_clip_path, b"video-clip-smoke-fixture")?;
    lib.db()?.execute(
        "INSERT INTO video_clips(id, en_text, zh_text, video_uri, created_at) VALUES('ui-smoke-video-card', 'Flooring includes tile, wood and carpet.', '地板材料包括瓷砖、木材和地毯。', ?, '2026-12-15 00:00:00')",
        rusqlite::params![video_clip_path.to_string_lossy()],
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
    reader_scroll_retries: usize,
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
            reader_scroll_retries: 0,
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
    fn draw(window: &Window, cx: &mut Context<AppView>) {
        cx.notify();
        let handle = window.window_handle();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| window.draw(cx).clear(cx));
        });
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
            11 => {
                // Regression: video word with BOTH an annotation AND a saved flashcard
                // must never panic from duplicate `.tooltip(...)`, annotated words must
                // align vertically with unannotated words on the same line, and cross-cue
                // selection must keep the second line's leading word while skipping Chinese.
                app.assistant_open = false;
                app.handle(Action::Page("video".into()), window, cx);
                app.video.tab = 0;
                app.video.transcript_open = false;
                let cues = vec![
                    Cue::with_parts(
                        0.0,
                        4.0,
                        "Oh wow, that definitely qualifies as an interesting first day.",
                        "哇，那可真算得上是个有意思的上班第一天。",
                        Some(clarora_gpui::language::TargetLang::Zh),
                    ),
                    Cue::with_parts(
                        35.0,
                        38.5,
                        "Natural stuff survived only in niche",
                        "天然靛蓝只在小众",
                        Some(clarora_gpui::language::TargetLang::Zh),
                    ),
                    Cue::with_parts(
                        38.5,
                        42.0,
                        "applications and local traditions.",
                        "用途和地方传统中得以保留。",
                        Some(clarora_gpui::language::TargetLang::Zh),
                    ),
                ];
                app.video.set_cues(cues);
                let anchor = clarora_gpui::annotations::Anchor {
                    start: 0.0,
                    end: 4.0,
                    quote: "qualifies as".into(),
                    cue_text: "Oh wow, that definitely qualifies as an interesting first day."
                        .into(),
                };
                app.video.annotations = vec![clarora_gpui::annotations::Annotation::new(
                    "video",
                    "ui-smoke-video-ann",
                    &anchor,
                    "算得上是",
                )];
                app.video.rebuild_annotation_cues();
                // Mark the exact same cue range as saved flashcard so "qualifies" has BOTH
                // an annotation and a saved flashcard tooltip.
                app.video_saved = vec![clarora_gpui::clip_marks::Range {
                    start: 0.0,
                    end: 4.0,
                    inferred: false,
                    saved: clarora_gpui::clip_marks::Saved {
                        kind: "video".into(),
                        id: "ui-smoke-video-card".into(),
                        front: "qualifies as".into(),
                        media: String::new(),
                        start: 0.0,
                        end: 4.0,
                    },
                }];
                app.subtitle_text.borrow_mut().documents(
                    clarora_gpui::subtitle_selection::Document::new(
                        app.audio.current_id.clone(),
                        &app.audio.cues,
                    ),
                    clarora_gpui::subtitle_selection::Document::new(
                        "ui-smoke-video".into(),
                        &app.video.cues,
                    ),
                );
                app.video.scroll.scroll_to(ListOffset {
                    item_ix: 0,
                    offset_in_item: px(0.),
                });
                Self::draw(window, cx);
                self.advance();
            }
            12 => {
                // Verify real GPUI layout of annotated + saved video word succeeded without
                // panicking and that annotated words do not shift vertically above siblings.
                let fragments = app
                    .subtitle_text
                    .borrow()
                    .probe_fragments(subtitle_text_ui::Surface::Video);
                ensure!(
                    !fragments.is_empty(),
                    "video cue fragments were not prepainted in VideoStudyPanel"
                );
                let doc = clarora_gpui::subtitle_selection::Document::new(
                    "ui-smoke-video".into(),
                    &app.video.cues,
                );
                let def_range = doc.cues[0].words[3].clone(); // "definitely" (plain)
                let qual_range = doc.cues[0].words[4].clone(); // "qualifies" (annotated + saved)
                if let (Some((_, def_bounds)), Some((_, qual_bounds))) = (
                    fragments.iter().find(|(r, _)| *r == def_range),
                    fragments.iter().find(|(r, _)| *r == qual_range),
                ) {
                    // Only compare when both words sit on the same wrapped line.
                    if (f32::from(def_bounds.top()) - f32::from(qual_bounds.top())).abs() < 12.0 {
                        let dy = (f32::from(def_bounds.top()) - f32::from(qual_bounds.top())).abs();
                        ensure!(
                            dy <= 1.0,
                            "annotated word vertically shifted vs sibling word: dy={dy}px (plain={def_bounds:?}, annotated={qual_bounds:?})"
                        );
                    }
                }
                // Cross-cue selection from "in niche" (cue 1) through "applications" (cue 2).
                let start = doc.text.find("in niche").context("missing 'in niche'")?;
                let end = doc
                    .text
                    .find("applications")
                    .context("missing 'applications'")?
                    + "applications".len();
                app.subtitle_text.borrow_mut().select_doc_range(
                    subtitle_text_ui::Surface::Video,
                    start,
                    end,
                );
                let sel = app
                    .subtitle_text
                    .borrow()
                    .annotation_selection_video()
                    .context("cross-cue video annotation selection returned None")?;
                ensure!(
                    sel.0 == 1 && sel.1 == 2 && sel.2 == "in niche applications",
                    "cross-cue video selection dropped leading word or leaked Chinese: {sel:?}"
                );
                app.subtitle_text.borrow_mut().clear();

                // Long-video (2,000 cues) O(1) active_at + cached has_translation + skill match_cache invalidation.
                let mut long_cues = Vec::with_capacity(2000);
                for i in 0..2000usize {
                    let s = i as f64 * 1.5;
                    long_cues.push(Cue {
                        track: None,
                        start: s,
                        end: s + 1.3,
                        text: format!("Long lecture sentence {i}."),
                    });
                }
                app.video.set_cues(long_cues);
                ensure!(
                    !app.video
                        .has_translation(clarora_gpui::language::TargetLang::Zh)
                        && !app
                            .video
                            .has_translation(clarora_gpui::language::TargetLang::Es),
                    "cached has_translation mismatch on English-only long video"
                );
                for t in [
                    0.1,
                    1.35,
                    1.6,
                    3.1,
                    1500.0 * 1.5 + 0.4,
                    1501.0 * 1.5 + 0.4,
                    9999.0,
                ] {
                    let expected = video_subtitles::active(&app.video.cues, t);
                    let actual = app.video.active_at(t);
                    ensure!(
                        actual == expected,
                        "VideoState::active_at({t})={actual:?} != video_subtitles::active={expected:?}"
                    );
                    app.video.active = actual;
                }
                // SkillBook match_cache must clear when set_book replaces the book.
                let skill_dir = app.lib.root.join("ui-smoke-skills");
                fs::create_dir_all(&skill_dir)?;
                let book = clarora_gpui::learning_skills::SkillBook::load(&skill_dir)?;
                let _ = book.upsert(
                    &skill_dir,
                    &clarora_gpui::learning_skills::Skill {
                        id: String::new(),
                        title: "in niche".into(),
                        summary: "小众领域".into(),
                        examples: vec![],
                        patterns: vec!["in niche".into()],
                        sources: vec![],
                        enabled: true,
                    },
                )?;
                let loaded = clarora_gpui::learning_skills::SkillBook::load(&skill_dir)?;
                app.learning_skills.set_book(loaded);
                ensure!(
                    app.learning_skills
                        .cached_matches("Survived only in niche markets.")
                        .len()
                        == 1,
                    "skill match_cache did not return match after set_book"
                );
                app.learning_skills
                    .set_book(clarora_gpui::learning_skills::SkillBook::default());
                ensure!(
                    app.learning_skills
                        .cached_matches("Survived only in niche markets.")
                        .is_empty(),
                    "skill match_cache returned stale match after set_book cleared book"
                );

                self.note(
                    "video double-tooltip safety, baseline alignment, cross-cue selection, long-video caches, and skill cache invalidation",
                    app,
                )?;
                self.advance();
            }
            13 => {
                // Regression: single-turn assistant answer must scroll vertically when
                // overflowing (`card.flex_shrink_0()`), and Markdown tables must allow
                // horizontal scrolling (`overflow.x = Scroll`).
                ensure!(
                    assistant_history_ui::answer_table_style().overflow.x
                        == Some(gpui::Overflow::Scroll),
                    "assistant markdown table lost horizontal scroll style"
                );
                if !app.assistant_open {
                    app.open_assistant(window, cx);
                    app.assistant.slide = None;
                    app.assistant.slide_position = 1.;
                }
                if app.chat.is_loading() || app.chat.context != clarora_gpui::assistant::CONTEXT {
                    return Ok(false);
                }
                let mut long_answer = String::from(
                    "| Col A | Col B | Col C | Col D | Col E |\n|---|---|---|---|---|\n| alpha | beta | gamma | delta | epsilon |\n\n",
                );
                for i in 1..=65 {
                    long_answer.push_str(&format!(
                        "{i}. Detailed explanation line {i} verifying single-turn vertical scrolling inside the assistant sidebar.\n\n"
                    ));
                }
                app.chat.history = vec![
                    json!({"role": "user", "content": "请详细拆解这段长句子的语法和词汇用法"}),
                    json!({"role": "assistant", "content": long_answer}),
                ];
                app.sync_assistant_history(cx);
                Self::draw(window, cx);
                self.advance();
            }
            14 => {
                // gpui-kit 1.0 TextView::markdown parses Markdown asynchronously on
                // first mount; pump draws until the parsed 65-line answer lays out
                // (bounded so a real scroll regression still fails promptly).
                let max_h = app.assistant.scroll.max_offset().y;
                if max_h <= px(50.) && self.started.elapsed() < Duration::from_secs(8) {
                    Self::draw(window, cx);
                    return Ok(false);
                }
                let scroll_bounds = app.assistant.scroll.bounds();
                let item0_bounds = app.assistant.scroll.bounds_for_item(0);
                let history_len = app.chat.history.len();
                let has_view = app.assistant.history_view.is_some();
                ensure!(
                    max_h > px(50.),
                    "single-turn assistant answer cannot scroll vertically (max_offset.y={max_h:?}, scroll_bounds={scroll_bounds:?}, item0_bounds={item0_bounds:?}, history_len={history_len}, has_view={has_view}, assistant_open={}, width={})",
                    app.assistant_open,
                    app.assistant_width
                );
                app.assistant.scroll.set_offset(point(px(0.), -px(80.)));
                Self::draw(window, cx);
                self.advance();
            }
            15 => {
                let offset_y = app.assistant.scroll.offset().y;
                ensure!(
                    offset_y < px(-10.),
                    "single-turn assistant scroll offset did not persist after scroll (y={offset_y:?})"
                );
                self.note(
                    "single-turn assistant answer scrolls vertically and keeps table horizontal scroll",
                    app,
                )?;
                app.assistant_open = false;

                // Regression: video flashcard renders video stage + subtitles + blind mode.
                app.handle(Action::Page("flashcard".into()), window, cx);
                if let Some(pos) = app
                    .cards
                    .iter()
                    .position(|card| card.kind == "video" && card.id == "ui-smoke-video-card")
                {
                    app.index = pos;
                }
                let card = app
                    .current_card()
                    .context("video flashcard fixture missing from review queue")?;
                ensure!(
                    card.kind == "video",
                    "expected video flashcard, got {}",
                    card.kind
                );
                app.card_playback.mode =
                    clarora_gpui::flashcard_play_mode::FlashcardPlayMode::BlindThenReveal {
                        blind: 2,
                        reveal: 2,
                    };
                Self::draw(window, cx);
                self.advance();
            }
            16 => {
                ensure!(
                    app.page == "flashcard"
                        && app.current_card().is_some_and(|card| card.kind == "video"),
                    "video flashcard did not stay active after native draw"
                );
                self.note(
                    "video flashcard with subtitles and blind-listening mode draws cleanly",
                    app,
                )?;
                self.advance();
            }
            17 => {
                // Regression: long reflowing EPUB pages inside the document reader
                // must stay bounded by the viewport and scroll vertically.
                let mut html = String::from(
                    "<!doctype html><html><head><title>Long EPUB Scroll Regression</title></head><body><article><h1>Long EPUB Scroll Regression</h1>",
                );
                for i in 0..40 {
                    html.push_str(&format!(
                        "<p>Paragraph {i} keeps enough words in this article so that the reflowing document reader grows taller than the viewport and must scroll vertically instead of stretching to its full content height.</p>"
                    ));
                }
                html.push_str("</article></body></html>");
                let cancel = clarora_gpui::process::cancel_token();
                let epub = clarora_gpui::web_doc::build_epub_from_html(
                    &app.lib,
                    &html,
                    "https://example.com/long-epub-scroll-regression",
                    false,
                    &cancel,
                )?;
                let reading = clarora_gpui::ebook::open(&app.lib, &epub, false, &cancel)?;
                ensure!(
                    reading
                        .book
                        .pages
                        .iter()
                        .map(|page| page.blocks.len())
                        .sum::<usize>()
                        >= 40,
                    "long EPUB fixture did not preserve its 40 paragraphs"
                );
                app.reading.document_text = reading.full_text();
                app.reading.pdf_path = Some(epub);
                app.reading.pdf_image = None;
                app.reading.pdf_bookmarks.clear();
                app.reading.library_open = false;
                app.reading.toc_open = false;
                app.reading.ebook_reading = Some(reading);
                app.page = "pdf".into();
                app.page_scroll.set_offset(point(px(0.), px(0.)));
                Self::draw(window, cx);
                self.note("long EPUB document reader opens", app)?;
                self.advance();
            }
            18 => {
                let max_h = app.page_scroll.max_offset().y;
                if max_h <= px(100.) {
                    if self.reader_scroll_retries < 60 {
                        self.reader_scroll_retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    ensure!(
                        max_h > px(100.),
                        "long EPUB document reader cannot scroll vertically (max_offset.y={max_h:?}, bounds={:?}, retries={})",
                        app.page_scroll.bounds(),
                        self.reader_scroll_retries
                    );
                }
                app.page_scroll.set_offset(point(px(0.), px(-80.)));
                Self::draw(window, cx);
                self.advance();
            }
            19 => {
                let offset_y = app.page_scroll.offset().y;
                ensure!(
                    offset_y <= px(-40.),
                    "long EPUB document reader scroll offset did not persist after scroll (y={offset_y:?})"
                );
                self.note("long EPUB document reader scrolls vertically", app)?;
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
