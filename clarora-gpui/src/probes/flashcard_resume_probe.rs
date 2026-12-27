//! Native resume acceptance for the real AppView flashcard stage.
// Failure scenarios specified before production changes:
// - Cold start on the flashcard page always plays card zero.
// - Leaving for any other page and returning forgets the studied card.
// - Next/Previous/Grade/Suspend/SaveSentence do not update the saved place.
// - Discover or the saved-card list overwrites the flashcard place.
// - Switching scheduled review/category restores the wrong scope or plays the
//   old list's card zero before the new snapshot arrives.
// - A graded/suspended/deleted saved card jumps back to card zero.
// - A freshly saved sentence card loses to an older restore position.
// - Corrupt persisted JSON crashes or blocks navigation.
// - Free browsing accepts a grade or mutates schedules/stats/undo state.
// - A forgotten card is immediately pushed back into the current round.
// - Undo loses the restored card/slot or leaves stale summary/round state.
// - Grading the last card skips the summary, or weak practice includes good cards.
use crate::*;
use clarora_gpui::flashcard_resume::{self, Position};

const SENTENCE: &str = "sentence";
const NEW_FRONT: &str = "A brand new resume sentence.";

pub(crate) fn prepare(out: &Path) -> Result<Library> {
    fs::create_dir_all(out)?;
    let lib = Library::open(out.join("library"))?;
    for n in 1..=4 {
        lib.put(
            "sentence_cards",
            json!({
                "id": format!("resume-{n}"),
                "text": format!("Resume sentence {n}."),
                "translation": format!("恢复句子 {n}。"),
                "notes": "",
                "created_at": format!("2026-01-01T00:00:0{n}Z")
            }),
        )?;
    }
    for n in 1..=2 {
        lib.put(
            "words",
            json!({
                "word": format!("resume-word-{n}"),
                "meaning": format!("恢复单词 {n}"),
                "source": "probe",
                "created_at": format!("2026-01-02T00:00:0{n}Z")
            }),
        )?;
    }
    lib.set_settings(&[
        ("last_page", "flashcard"),
        ("flashcard_due", "false"),
        ("flashcard_filter", SENTENCE),
        ("review_loop", "false"),
    ])?;
    let card = Card {
        kind: SENTENCE.into(),
        id: "resume-3".into(),
        front: "Resume sentence 3.".into(),
        back: "恢复句子 3。".into(),
        media: String::new(),
        start: 0.,
        end: 0.,
    };
    flashcard_resume::save(&lib, false, SENTENCE, &card, 2)?;
    Ok(lib)
}

pub(crate) struct Probe {
    out: PathBuf,
    started: Instant,
    stage_started: Instant,
    stage: usize,
    cases: Vec<Value>,
    revision: u64,
    finished: bool,
}

impl Probe {
    pub(crate) fn new(out: &Path) -> Self {
        Self {
            out: out.to_path_buf(),
            started: Instant::now(),
            stage_started: Instant::now(),
            stage: 0,
            cases: vec![],
            revision: 0,
            finished: false,
        }
    }
    fn report(&self, passed: Option<bool>, error: Option<String>) -> Result<()> {
        fs::write(
            self.out.join("flashcard-resume-report.json"),
            serde_json::to_vec_pretty(&json!({
                "passed":passed,
                "error":error,
                "stage":self.stage,
                "elapsed_ms":self.started.elapsed().as_millis(),
                "cases":self.cases,
                "hidden_window":true,
                "actual_app_view":true,
                "mouse_keyboard_visual_verified":false,
                "independent_review":false
            }))?,
        )?;
        Ok(())
    }
    fn advance(&mut self) {
        self.stage += 1;
        self.stage_started = Instant::now();
    }
    fn note(&mut self, case: &str, app: &AppView) -> Result<()> {
        self.cases.push(json!({
            "case":case,
            "passed":true,
            "stage":self.stage,
            "page":app.page,
            "index":app.index,
            "card":app.current_card().map(|card| json!({"kind":card.kind,"id":card.id})),
            "saved":saved(app, false, SENTENCE).map(position)
        }));
        self.report(None, None)
    }
    fn require_saved(
        &mut self,
        case: &str,
        app: &AppView,
        due: bool,
        filter: &str,
        id: &str,
        index: usize,
    ) -> Result<()> {
        let position = saved(app, due, filter).with_context(|| format!("缺少保存位置：{case}"))?;
        let card = app.current_card().context("当前没有卡片")?;
        ensure!(
            position.kind == card.kind
                && position.id == id
                && position.index == index
                && card.id == id
                && app.index == index,
            "{case}: expected {id}@{index}, saved {position:?}, current {}@{}",
            card.id,
            app.index
        );
        self.note(case, app)
    }
    fn ready(app: &AppView) -> bool {
        app.cards_ready() && !app.cards.is_empty()
    }
    fn write_position(
        app: &AppView,
        due: bool,
        filter: &str,
        kind: &str,
        id: &str,
        index: usize,
    ) -> Result<()> {
        let mut map =
            match serde_json::from_str::<Value>(&app.lib.setting(flashcard_resume::SETTING)?) {
                Ok(Value::Object(map)) => map,
                _ => serde_json::Map::new(),
            };
        map.insert(
            flashcard_resume::scope_key(due, filter),
            json!({"kind":kind,"id":id,"index":index}),
        );
        app.lib
            .set_setting(flashcard_resume::SETTING, &Value::Object(map).to_string())
    }
    fn step(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        ensure!(
            self.started.elapsed() < Duration::from_secs(80),
            "flashcard resume timeout at stage {}; status={}",
            self.stage,
            app.status
        );
        match self.stage {
            0 => {
                if !Self::ready(app) {
                    return Ok(false);
                }
                // Cold start must already have resumed before playback.
                ensure!(
                    app.page == "flashcard"
                        && !app.due
                        && app.card_filter == SENTENCE
                        && app.cards.len() == 4,
                    "unexpected cold-start scope: page={}, due={}, filter={}, cards={}",
                    app.page,
                    app.due,
                    app.card_filter,
                    app.cards.len()
                );
                ensure!(
                    !app.revealed && app.history.is_empty() && !app.restore_flashcard_position,
                    "cold start restored stale reveal/history"
                );
                self.require_saved(
                    "cold start resumes the saved card before playing",
                    app,
                    false,
                    SENTENCE,
                    "resume-3",
                    2,
                )?;
                self.advance();
            }
            1 => {
                app.handle(Action::Next, window, cx);
                self.require_saved(
                    "Next saves the newly selected card",
                    app,
                    false,
                    SENTENCE,
                    "resume-4",
                    3,
                )?;
                self.advance();
            }
            2 => {
                app.handle(Action::Previous, window, cx);
                self.require_saved(
                    "Previous saves the returned card",
                    app,
                    false,
                    SENTENCE,
                    "resume-3",
                    2,
                )?;
                app.handle(Action::Page("settings".into()), window, cx);
                self.advance();
            }
            3 => {
                if app.page != "settings" {
                    return Ok(false);
                }
                ensure!(
                    saved(app, false, SENTENCE)
                        .is_some_and(|position| position.id == "resume-3" && position.index == 2),
                    "leaving the flashcard page lost the saved place"
                );
                app.handle(Action::Page("flashcard".into()), window, cx);
                self.advance();
            }
            4 => {
                if !Self::ready(app) {
                    return Ok(false);
                }
                ensure!(
                    !app.revealed && app.history.is_empty(),
                    "mode return left stale reveal/history"
                );
                self.require_saved(
                    "returning to the flashcard page resumes the saved card",
                    app,
                    false,
                    SENTENCE,
                    "resume-3",
                    2,
                )?;
                app.handle(Action::Page("discover".into()), window, cx);
                self.advance();
            }
            5 => {
                if app.page != "discover" || !Self::ready(app) {
                    return Ok(false);
                }
                ensure!(
                    !app.restore_flashcard_position,
                    "discover inherited the flashcard restore request"
                );
                for _ in 0..3 {
                    app.handle(Action::Next, window, cx);
                }
                ensure!(
                    saved(app, false, SENTENCE)
                        .is_some_and(|position| position.id == "resume-3" && position.index == 2),
                    "discover browsing overwrote the flashcard place"
                );
                ensure!(
                    saved(app, false, "all").is_none(),
                    "discover created a flashcard position for its own list"
                );
                app.handle(Action::Page("flashcard".into()), window, cx);
                self.advance();
            }
            6 => {
                if !Self::ready(app) {
                    return Ok(false);
                }
                self.require_saved(
                    "discover does not pollute the flashcard resume position",
                    app,
                    false,
                    SENTENCE,
                    "resume-3",
                    2,
                )?;
                app.handle(Action::Filter("word".into()), window, cx);
                self.advance();
            }
            7 => {
                if !Self::ready(app) || app.card_filter != "word" {
                    return Ok(false);
                }
                ensure!(
                    saved(app, false, "word").is_none()
                        && app.index == 0
                        && app.current_card().is_some_and(|card| card.kind == "word"),
                    "a never-visited category did not start at its first card"
                );
                app.handle(Action::Next, window, cx);
                self.require_saved(
                    "each category remembers its own place",
                    app,
                    false,
                    "word",
                    &app.current_card().context("word card")?.id,
                    1,
                )?;
                app.handle(Action::Filter(SENTENCE.into()), window, cx);
                self.advance();
            }
            8 => {
                if !Self::ready(app) || app.card_filter != SENTENCE {
                    return Ok(false);
                }
                self.require_saved(
                    "returning to a category restores that category's place",
                    app,
                    false,
                    SENTENCE,
                    "resume-3",
                    2,
                )?;
                ensure!(
                    saved(app, false, "word").is_some_and(|position| position.index == 1),
                    "switching category erased the other category's place"
                );
                app.handle(Action::ReviewMode(true), window, cx);
                self.advance();
            }
            9 => {
                if !Self::ready(app) || !app.due || app.card_filter != SENTENCE {
                    return Ok(false);
                }
                ensure!(
                    saved(app, true, SENTENCE).is_none() && app.index == 0,
                    "a never-visited review mode did not start at the first card"
                );
                app.handle(Action::Next, window, cx);
                self.require_saved(
                    "scheduled review remembers its own place",
                    app,
                    true,
                    SENTENCE,
                    "resume-2",
                    1,
                )?;
                app.handle(Action::ReviewMode(false), window, cx);
                self.advance();
            }
            10 => {
                if !Self::ready(app) || app.due {
                    return Ok(false);
                }
                self.require_saved(
                    "browsing and scheduled review keep independent places",
                    app,
                    false,
                    SENTENCE,
                    "resume-3",
                    2,
                )?;
                // Free browsing can flip and navigate, but grading must be
                // rejected without touching schedules, stats or saved places.
                app.handle(Action::Flip, window, cx);
                ensure!(
                    app.revealed,
                    "browsing card did not flip for grade rejection"
                );
                let due_before = saved(app, true, SENTENCE).map(position);
                app.handle(Action::Grade("good".into()), window, cx);
                ensure!(
                    app.status.contains("只有在计划复习中才能评分")
                        && !app.due
                        && app.revealed
                        && app.cards.len() == 4
                        && app.index == 2,
                    "free browsing grade was not rejected cleanly: status={:?}, due={}, revealed={}, cards={}, index={}",
                    app.status,
                    app.due,
                    app.revealed,
                    app.cards.len(),
                    app.index
                );
                ensure!(
                    app.current_card().is_some_and(|card| card.id == "resume-3")
                        && saved(app, false, SENTENCE)
                            .is_some_and(|p| p.id == "resume-3" && p.index == 2)
                        && saved(app, true, SENTENCE).map(position) == due_before
                        && app.grade_undo.is_none()
                        && app.review_session.total() == 0
                        && app.lib.list("review_schedule")?.is_empty()
                        && app.lib.list("study_stats")?.is_empty(),
                    "free browsing grade mutated card queue, schedule, stats or undo state"
                );
                self.note(
                    "free browsing rejects grading without mutating review state",
                    app,
                )?;
                app.handle(Action::Flip, window, cx);
                ensure!(
                    !app.revealed,
                    "browsing card did not collapse after rejected grade"
                );
                app.handle(Action::ReviewMode(true), window, cx);
                self.advance();
            }
            11 => {
                if !Self::ready(app) || !app.due {
                    return Ok(false);
                }
                self.require_saved(
                    "switching back restores the scheduled review place",
                    app,
                    true,
                    SENTENCE,
                    "resume-2",
                    1,
                )?;
                ensure!(
                    !app.revealed && app.review_session.started.is_some(),
                    "scheduled review did not start cleanly"
                );
                app.handle(Action::Flip, window, cx);
                app.handle(Action::Grade("again".into()), window, cx);
                ensure!(
                    app.status.contains("已评分")
                        && app.due
                        && app.cards.len() == 3
                        && !app.revealed
                        && app.grade_undo.is_some()
                        && app.review_session.again == 1
                        && app.review_session.hard == 0
                        && app.review_session.good == 0
                        && app.review_session.weak.len() == 1
                        && app.review_session.weak[0].id == "resume-2",
                    "forgot grade did not complete cleanly: status={:?}, due={}, cards={}, revealed={}, undo={}, again={}, weak={}",
                    app.status,
                    app.due,
                    app.cards.len(),
                    app.revealed,
                    app.grade_undo.is_some(),
                    app.review_session.again,
                    app.review_session.weak.len()
                );
                let now = chrono::Utc::now();
                let schedule = app.lib.list("review_schedule")?;
                ensure!(
                    app.cards.iter().all(|card| card.id != "resume-2")
                        && app
                            .lib
                            .cards_for_kind(true, SENTENCE)?
                            .iter()
                            .all(|card| card.id != "resume-2")
                        && schedule.len() == 1
                        && schedule[0]["card_kind"] == json!(SENTENCE)
                        && schedule[0]["card_id"] == json!("resume-2")
                        && schedule[0]["reps"].as_i64() == Some(1)
                        && schedule[0]["due_at"]
                            .as_str()
                            .and_then(|due| chrono::DateTime::parse_from_rfc3339(due).ok())
                            .is_some_and(|due| due > now),
                    "forgot card immediately returned to the queue or its 10-minute due was not saved: {schedule:?}"
                );
                self.require_saved(
                    "a forgotten card leaves the queue and saves the next card",
                    app,
                    true,
                    SENTENCE,
                    "resume-3",
                    1,
                )?;
                self.advance();
            }
            12 => {
                if !Self::ready(app) || !app.due {
                    return Ok(false);
                }
                ensure!(
                    app.grade_undo.is_some()
                        && app.current_card().is_some_and(|card| card.id == "resume-3"),
                    "forgot-grade undo state was lost before undo"
                );
                app.handle(Action::UndoGrade, window, cx);
                ensure!(
                    app.status.contains("已撤销上一评分")
                        && app.due
                        && app.cards.len() == 4
                        && app.index == 1
                        && app.revealed
                        && app.current_card().is_some_and(|card| card.id == "resume-2")
                        && app.grade_undo.is_none()
                        && app.review_session.total() == 0
                        && app.review_session.again == 0
                        && app.review_session.weak.is_empty()
                        && app.lib.list("review_schedule")?.is_empty()
                        && app.lib.list("study_stats")?.is_empty(),
                    "undo did not restore the forgotten card, schedule, stats or round counters: status={:?}, cards={}, index={}, revealed={}, undo={}, schedule={:?}, stats={:?}",
                    app.status,
                    app.cards.len(),
                    app.index,
                    app.revealed,
                    app.grade_undo.is_some(),
                    app.lib.list("review_schedule")?,
                    app.lib.list("study_stats")?
                );
                self.require_saved(
                    "undo restores the forgotten card and its saved place",
                    app,
                    true,
                    SENTENCE,
                    "resume-2",
                    1,
                )?;
                self.advance();
            }
            13 => {
                if !Self::ready(app) || !app.due {
                    return Ok(false);
                }
                ensure!(
                    app.revealed && app.current_card().is_some_and(|card| card.id == "resume-2"),
                    "undo did not leave the restored card ready for grading"
                );
                app.handle(Action::Grade("good".into()), window, cx);
                ensure!(
                    app.status.contains("已评分")
                        && app.due
                        && app.cards.len() == 3
                        && !app.revealed
                        && app.grade_undo.is_some()
                        && app.review_session.good == 1
                        && app.review_session.again == 0
                        && app.review_session.hard == 0
                        && app.review_session.weak.is_empty(),
                    "scheduled review good grade did not complete: status={:?}, due={}, cards={}, revealed={}, good={}, weak={}",
                    app.status,
                    app.due,
                    app.cards.len(),
                    app.revealed,
                    app.review_session.good,
                    app.review_session.weak.len()
                );
                self.require_saved(
                    "scheduled review grade saves the next current card",
                    app,
                    true,
                    SENTENCE,
                    "resume-3",
                    1,
                )?;
                app.handle(Action::Page("settings".into()), window, cx);
                self.advance();
            }
            14 => {
                if app.page != "settings" {
                    return Ok(false);
                }
                ensure!(
                    saved(app, true, SENTENCE)
                        .is_some_and(|position| position.id == "resume-3" && position.index == 1)
                        && app
                            .lib
                            .cards_for_kind(true, SENTENCE)?
                            .iter()
                            .all(|card| card.id != "resume-2"),
                    "leaving after scheduled grade lost the place or re-queued the graded card"
                );
                app.handle(Action::Page("flashcard".into()), window, cx);
                self.advance();
            }
            15 => {
                if !Self::ready(app) || !app.due {
                    return Ok(false);
                }
                ensure!(
                    !app.revealed && app.grade_undo.is_none(),
                    "returning to scheduled review retained stale reveal or undo state"
                );
                self.require_saved(
                    "scheduled review grade survives leaving and returning",
                    app,
                    true,
                    SENTENCE,
                    "resume-3",
                    1,
                )?;
                app.handle(Action::Flip, window, cx);
                app.handle(Action::Grade("again".into()), window, cx);
                let now = chrono::Utc::now();
                ensure!(
                    app.status.contains("已评分")
                        && app.due
                        && app.cards.len() == 2
                        && !app.revealed
                        && app.review_session.again == 1
                        && app.review_session.hard == 0
                        && app.review_session.good == 0
                        && app.review_session.weak.len() == 1
                        && app.review_session.weak[0].id == "resume-3"
                        && app.lib.list("review_schedule")?.iter().any(|row| {
                            row["card_id"] == json!("resume-3")
                                && row["reps"].as_i64() == Some(1)
                                && row["due_at"]
                                    .as_str()
                                    .and_then(|due| chrono::DateTime::parse_from_rfc3339(due).ok())
                                    .is_some_and(|due| due > now)
                        }),
                    "resumed round forgot grade failed: status={:?}, cards={}, again={}, weak={:?}",
                    app.status,
                    app.cards.len(),
                    app.review_session.again,
                    app.review_session
                        .weak
                        .iter()
                        .map(|card| card.id.clone())
                        .collect::<Vec<_>>()
                );
                ensure!(
                    app.cards.iter().all(|card| card.id != "resume-3")
                        && app
                            .lib
                            .cards_for_kind(true, SENTENCE)?
                            .iter()
                            .all(|card| card.id != "resume-3"),
                    "forgotten card returned to the current round instead of waiting 10 minutes"
                );
                self.require_saved(
                    "a forgotten card in the resumed round stays out of the queue",
                    app,
                    true,
                    SENTENCE,
                    "resume-4",
                    1,
                )?;
                self.advance();
            }
            16 => {
                if !Self::ready(app) || !app.due {
                    return Ok(false);
                }
                ensure!(
                    !app.revealed && app.current_card().is_some_and(|card| card.id == "resume-4"),
                    "expected resume-4 before hard grading"
                );
                app.handle(Action::Flip, window, cx);
                app.handle(Action::Grade("hard".into()), window, cx);
                ensure!(
                    app.status.contains("已评分")
                        && app.due
                        && app.cards.len() == 1
                        && app.index == 0
                        && !app.revealed
                        && app.review_session.again == 1
                        && app.review_session.hard == 1
                        && app.review_session.good == 0
                        && app.review_session.weak.len() == 2
                        && app.review_session.weak[0].id == "resume-3"
                        && app.review_session.weak[1].id == "resume-4",
                    "hard grade did not record weak cards or wrap to the remaining card: status={:?}, cards={}, index={}, again={}, hard={}, weak={:?}",
                    app.status,
                    app.cards.len(),
                    app.index,
                    app.review_session.again,
                    app.review_session.hard,
                    app.review_session
                        .weak
                        .iter()
                        .map(|card| card.id.clone())
                        .collect::<Vec<_>>()
                );
                self.require_saved(
                    "hard grade records a weak card and saves the wrapped current card",
                    app,
                    true,
                    SENTENCE,
                    "resume-1",
                    0,
                )?;
                self.advance();
            }
            17 => {
                if !Self::ready(app) || !app.due {
                    return Ok(false);
                }
                ensure!(
                    !app.revealed
                        && app.cards.len() == 1
                        && app.current_card().is_some_and(|card| card.id == "resume-1"),
                    "expected resume-1 as the final card of the round"
                );
                app.handle(Action::Flip, window, cx);
                app.handle(Action::Grade("good".into()), window, cx);
                ensure!(
                    app.status.contains("已评分")
                        && app.due
                        && app.cards.is_empty()
                        && app.index == 0
                        && !app.revealed
                        && app.grade_undo.is_some()
                        && app.review_session.summary_open
                        && app.review_session.finished
                        && app.review_session.total() == 3
                        && app.review_session.again == 1
                        && app.review_session.hard == 1
                        && app.review_session.good == 1
                        && app.review_session.weak.len() == 2
                        && app.review_session.weak[0].id == "resume-3"
                        && app.review_session.weak[1].id == "resume-4",
                    "last-card summary did not open with final round counts: status={:?}, cards={}, summary={}, finished={}, total={}, weak={:?}",
                    app.status,
                    app.cards.len(),
                    app.review_session.summary_open,
                    app.review_session.finished,
                    app.review_session.total(),
                    app.review_session
                        .weak
                        .iter()
                        .map(|card| card.id.clone())
                        .collect::<Vec<_>>()
                );
                self.note(
                    "grading the last card opens the summary with weak cards",
                    app,
                )?;
                self.advance();
            }
            18 => {
                if app.page != "flashcard" || !app.cards_ready() || !app.due {
                    return Ok(false);
                }
                ensure!(
                    app.review_session.summary_open
                        && app.review_session.finished
                        && app.cards.is_empty()
                        && app.grade_undo.is_some(),
                    "summary state did not survive until the next tick"
                );
                app.handle(Action::UndoGrade, window, cx);
                ensure!(
                    app.status.contains("已撤销上一评分")
                        && app.due
                        && app.cards.len() == 1
                        && app.index == 0
                        && app.revealed
                        && app.current_card().is_some_and(|card| card.id == "resume-1")
                        && app.grade_undo.is_none()
                        && !app.review_session.summary_open
                        && !app.review_session.finished
                        && app.review_session.total() == 2
                        && app.review_session.again == 1
                        && app.review_session.hard == 1
                        && app.review_session.good == 0
                        && app.review_session.weak.len() == 2,
                    "undo from last-card summary did not restore the card and close the summary: status={:?}, cards={}, revealed={}, summary={}, finished={}, total={}, weak={}",
                    app.status,
                    app.cards.len(),
                    app.revealed,
                    app.review_session.summary_open,
                    app.review_session.finished,
                    app.review_session.total(),
                    app.review_session.weak.len()
                );
                self.require_saved(
                    "undo from the last-card summary restores the card",
                    app,
                    true,
                    SENTENCE,
                    "resume-1",
                    0,
                )?;
                app.handle(Action::Grade("good".into()), window, cx);
                ensure!(
                    app.status.contains("已评分")
                        && app.due
                        && app.cards.is_empty()
                        && app.review_session.summary_open
                        && app.review_session.finished
                        && app.review_session.total() == 3
                        && app.review_session.good == 1
                        && app.review_session.weak.len() == 2,
                    "re-grading the restored last card did not reopen the summary: status={:?}, cards={}, summary={}, total={}, good={}",
                    app.status,
                    app.cards.len(),
                    app.review_session.summary_open,
                    app.review_session.total(),
                    app.review_session.good
                );
                self.note("re-grading the restored last card reopens the summary", app)?;
                self.advance();
            }
            19 => {
                if app.page != "flashcard" || !app.cards_ready() || !app.due {
                    return Ok(false);
                }
                ensure!(
                    app.review_session.summary_open && app.review_session.weak.len() == 2,
                    "weak-card practice requires an open summary with weak cards"
                );
                app.handle(Action::WeakCardsPractice, window, cx);
                let weak_ids: Vec<&str> = app
                    .review_session
                    .weak
                    .iter()
                    .map(|card| card.id.as_str())
                    .collect();
                ensure!(
                    app.status.contains("开始再练 2 张薄弱卡")
                        && app.due
                        && app.cards.len() == 2
                        && app.cards[0].id == "resume-3"
                        && app.cards[1].id == "resume-4"
                        && app.index == 0
                        && app.current_card().is_some_and(|card| card.id == "resume-3")
                        && app.history.is_empty()
                        && !app.revealed
                        && app.grade_undo.is_none()
                        && !app.review_session.summary_open
                        && !app.review_session.finished
                        && app.review_session.started.is_some()
                        && app.review_session.total() == 0
                        && weak_ids.is_empty(),
                    "weak-card practice did not start a fresh round with only weak cards: status={:?}, cards={:?}, index={}, summary={}, total={}, weak_remaining={:?}",
                    app.status,
                    app.cards
                        .iter()
                        .map(|card| card.id.clone())
                        .collect::<Vec<_>>(),
                    app.index,
                    app.review_session.summary_open,
                    app.review_session.total(),
                    weak_ids
                );
                self.note(
                    "weak-card practice starts a fresh round with forgotten and hard cards",
                    app,
                )?;
                app.handle(Action::ReviewMode(false), window, cx);
                self.advance();
            }
            20 => {
                if !Self::ready(app) || app.due {
                    return Ok(false);
                }
                ensure!(
                    !app.revealed && app.grade_undo.is_none(),
                    "browsing retained scheduled review state"
                );
                self.require_saved(
                    "switching back to browsing after weak practice restores its own place",
                    app,
                    false,
                    SENTENCE,
                    "resume-3",
                    2,
                )?;
                app.handle(Action::Page("settings".into()), window, cx);
                self.advance();
            }
            21 => {
                if app.page != "settings" {
                    return Ok(false);
                }
                // Recipe a now-missing card with a still-valid progress slot.
                Self::write_position(app, false, SENTENCE, SENTENCE, "resume-gone", 1)?;
                app.handle(Action::Page("flashcard".into()), window, cx);
                self.advance();
            }
            22 => {
                if !Self::ready(app) {
                    return Ok(false);
                }
                self.require_saved(
                    "a deleted saved card falls back to the same progress slot",
                    app,
                    false,
                    SENTENCE,
                    "resume-2",
                    1,
                )?;
                app.handle(Action::Page("settings".into()), window, cx);
                self.advance();
            }
            23 => {
                if app.page != "settings" {
                    return Ok(false);
                }
                Self::write_position(app, false, SENTENCE, SENTENCE, "resume-gone", 99)?;
                app.handle(Action::Page("flashcard".into()), window, cx);
                self.advance();
            }
            24 => {
                if !Self::ready(app) {
                    return Ok(false);
                }
                let last = app.cards.len() - 1;
                self.require_saved(
                    "an out-of-range saved index clamps to the last card",
                    app,
                    false,
                    SENTENCE,
                    "resume-4",
                    last,
                )?;
                // A fresh sentence card must beat this older browsing place.
                Self::write_position(app, false, SENTENCE, SENTENCE, "resume-1", 0)?;
                app.set(crate::InputKey::Front, NEW_FRONT, window, cx);
                app.set(crate::InputKey::Back, "新保存的句子卡。", window, cx);
                app.handle(Action::SaveSentence, window, cx);
                ensure!(
                    app.pending_card_focus.is_some(),
                    "SaveSentence did not request locating the new card"
                );
                self.advance();
            }
            25 => {
                if app.pending_card_focus.is_some()
                    || !app.cards.iter().any(|card| card.front == NEW_FRONT)
                {
                    return Ok(false);
                }
                let index = app
                    .cards
                    .iter()
                    .position(|card| card.front == NEW_FRONT)
                    .context("new sentence card missing")?;
                let card = app.cards[index].clone();
                ensure!(
                    app.index == index && app.current_card().is_some_and(|c| c.id == card.id),
                    "pending card focus did not win over the older resume position"
                );
                self.require_saved(
                    "a located new sentence card is saved as the current place",
                    app,
                    false,
                    SENTENCE,
                    &card.id,
                    index,
                )?;
                app.handle(Action::Page("settings".into()), window, cx);
                self.advance();
            }
            26 => {
                if app.page != "settings" {
                    return Ok(false);
                }
                app.lib
                    .set_setting(flashcard_resume::SETTING, "{ this is not json")?;
                app.handle(Action::Page("flashcard".into()), window, cx);
                self.advance();
            }
            27 => {
                if !Self::ready(app) {
                    return Ok(false);
                }
                ensure!(
                    app.index == 0 && app.current_card().is_some_and(|card| card.id == "resume-1"),
                    "corrupt saved JSON did not fall back to the first card"
                );
                self.note("corrupt saved JSON is ignored instead of crashing", app)?;
                app.handle(Action::Next, window, cx);
                let card = app.current_card().context("card after Next")?;
                ensure!(
                    saved(app, false, SENTENCE).is_some_and(|position| position.kind == card.kind
                        && position.id == card.id
                        && position.index == app.index),
                    "saving after corrupt JSON did not rewrite a usable position"
                );
                self.revision = app.data.revision;
                app.handle(Action::Suspend(true), window, cx);
                self.advance();
            }
            28 => {
                if app.data.revision <= self.revision {
                    return Ok(false);
                }
                let card = app.current_card().context("card after suspend refresh")?;
                ensure!(
                    saved(app, false, SENTENCE).is_some_and(|position| position.kind == card.kind
                        && position.id == card.id
                        && position.index == app.index),
                    "suspending did not save the refreshed current card"
                );
                self.note("suspend refreshes and keeps the saved current card", app)?;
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

fn saved(app: &AppView, due: bool, filter: &str) -> Option<Position> {
    flashcard_resume::load(&app.lib, due, filter)
}

fn position(position: Position) -> Value {
    json!({"kind":position.kind,"id":position.id,"index":position.index})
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
        ensure!(
            self.finished,
            "flashcard resume probe finished without a report"
        );
        Ok(())
    }
}
