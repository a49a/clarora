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
                app.handle(Action::ReviewMode(false), window, cx);
                self.advance();
            }
            12 => {
                if !Self::ready(app) || app.due {
                    return Ok(false);
                }
                self.require_saved(
                    "switching review mode again restores browsing",
                    app,
                    false,
                    SENTENCE,
                    "resume-3",
                    2,
                )?;
                app.handle(Action::Flip, window, cx);
                app.handle(Action::Grade("good".into()), window, cx);
                // resume-3 left the queue; the next card takes the same slot.
                self.require_saved(
                    "grading saves the newly current card",
                    app,
                    false,
                    SENTENCE,
                    "resume-4",
                    2,
                )?;
                app.handle(Action::Page("settings".into()), window, cx);
                self.advance();
            }
            13 => {
                if app.page != "settings" {
                    return Ok(false);
                }
                app.handle(Action::Page("flashcard".into()), window, cx);
                self.advance();
            }
            14 => {
                if !Self::ready(app) {
                    return Ok(false);
                }
                // Browse lists every card again on refresh, so the graded card
                // returns in its original slot and the saved card moves later.
                let last = app.cards.len() - 1;
                self.require_saved(
                    "graded progress survives leaving and returning",
                    app,
                    false,
                    SENTENCE,
                    "resume-4",
                    last,
                )?;
                app.handle(Action::Page("settings".into()), window, cx);
                self.advance();
            }
            15 => {
                if app.page != "settings" {
                    return Ok(false);
                }
                // Recipe a now-missing card with a still-valid progress slot.
                Self::write_position(app, false, SENTENCE, SENTENCE, "resume-gone", 1)?;
                app.handle(Action::Page("flashcard".into()), window, cx);
                self.advance();
            }
            16 => {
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
            17 => {
                if app.page != "settings" {
                    return Ok(false);
                }
                Self::write_position(app, false, SENTENCE, SENTENCE, "resume-gone", 99)?;
                app.handle(Action::Page("flashcard".into()), window, cx);
                self.advance();
            }
            18 => {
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
            19 => {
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
            20 => {
                if app.page != "settings" {
                    return Ok(false);
                }
                app.lib
                    .set_setting(flashcard_resume::SETTING, "{ this is not json")?;
                app.handle(Action::Page("flashcard".into()), window, cx);
                self.advance();
            }
            21 => {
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
            22 => {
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
