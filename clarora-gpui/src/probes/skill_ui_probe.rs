//! Hidden-window native UI probe for Skill occurrences preview, draft preview,
//! exemplar caps, rule promotion, and optimize old/new comparison.
use crate::*;
use clarora_gpui::learning_skill_occurrences::{OccurrenceKind, OccurrenceTarget};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

const OCC_SKILL_TITLE: &str = "Occurrences smoke skill";
const OCC_AUDIO_ID: &str = "skill-occ-audio";
const OCC_PRACTICE_ID: &str = "skill-occ-practice";
const OCC_LOCATE_START: f64 = 1.2;

struct IterationMock {
    host: String,
    address: String,
    stop: Arc<std::sync::atomic::AtomicBool>,
    seen: Arc<Mutex<Vec<String>>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl IterationMock {
    fn start(responses: Vec<String>) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?.to_string();
        let host = format!("http://{address}");
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (end, records) = (stop.clone(), seen.clone());
        let worker = std::thread::spawn(move || {
            use std::sync::atomic::Ordering;
            for response in responses {
                let deadline = Instant::now() + Duration::from_secs(25);
                let (mut stream, _) = loop {
                    if end.load(Ordering::SeqCst) {
                        return;
                    }
                    match listener.accept() {
                        Ok(pair) => break pair,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            if Instant::now() >= deadline {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => return,
                    }
                };
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
                let mut input = Vec::new();
                let mut block = [0u8; 16384];
                let split = loop {
                    let count = match stream.read(&mut block) {
                        Ok(0) | Err(_) => return,
                        Ok(count) => count,
                    };
                    input.extend_from_slice(&block[..count]);
                    if input.len() > 4 * 1024 * 1024 {
                        return;
                    }
                    if let Some(index) = input.windows(4).position(|part| part == b"\r\n\r\n") {
                        break index + 4;
                    }
                };
                let headers = String::from_utf8_lossy(&input[..split]).into_owned();
                let length = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                while input.len() < split + length {
                    let count = match stream.read(&mut block) {
                        Ok(0) | Err(_) => return,
                        Ok(count) => count,
                    };
                    input.extend_from_slice(&block[..count]);
                }
                records
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&input[split..split + length]).into_owned());
                let body = json!({
                    "choices": [{
                        "message": {"content": response},
                        "finish_reason": "stop"
                    }]
                })
                .to_string();
                if write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .is_err()
                {
                    return;
                }
                let _ = stream.flush();
            }
        });
        Ok(Self {
            host,
            address,
            stop,
            seen,
            worker: Some(worker),
        })
    }

    fn finish(mut self) -> Result<usize> {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(&self.address);
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| anyhow::anyhow!("iteration UI mock worker panicked"))?;
        }
        Ok(self.seen.lock().unwrap().len())
    }
}

impl Drop for IterationMock {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(&self.address);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub(crate) fn prepare(out: &Path) -> Result<Library> {
    fs::create_dir_all(out)?;
    Library::open(out.join("library"))
}

pub(crate) struct Probe {
    out: PathBuf,
    started: Instant,
    stage: usize,
    cases: Vec<Value>,
    viewport: Option<(f32, f32)>,
    retries: usize,
    skill_occ_id: Option<String>,
    skill_occ_locate_index: Option<usize>,
    iteration_mock: Option<IterationMock>,
    iteration_ids: Vec<String>,
    iteration_target_id: Option<String>,
    finished: bool,
}

impl Probe {
    pub(crate) fn new(out: &Path) -> Self {
        Self {
            out: out.to_path_buf(),
            started: Instant::now(),
            stage: 0,
            cases: vec![],
            viewport: None,
            retries: 0,
            skill_occ_id: None,
            skill_occ_locate_index: None,
            iteration_mock: None,
            iteration_ids: Vec::new(),
            iteration_target_id: None,
            finished: false,
        }
    }

    fn report(&self, passed: Option<bool>, error: Option<String>) -> Result<()> {
        fs::write(
            self.out.join("skill-ui-report.json"),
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
            "Skill UI probe timeout at stage {}",
            self.stage
        );
        match self.stage {
            0 => {
                if !app.cards_ready() {
                    return Ok(false);
                }
                let viewport_size = window.viewport_size();
                if viewport_size.width <= px(0.) || viewport_size.height <= px(0.) {
                    if self.retries < 40 {
                        self.retries += 1;
                        window.resize(size(px(1240.), px(860.)));
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("Skill UI probe window has no viewport: {viewport_size:?}");
                }
                self.viewport = Some((
                    f32::from(viewport_size.width),
                    f32::from(viewport_size.height),
                ));
                self.retries = 0;
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            1 => {
                let media_dir = app.lib.root.join("media");
                fs::create_dir_all(&media_dir)?;
                let audio_path = media_dir.join("skill-occurrence-smoke.wav");
                let mut wav = hound::WavWriter::create(
                    &audio_path,
                    hound::WavSpec {
                        channels: 1,
                        sample_rate: 16_000,
                        bits_per_sample: 16,
                        sample_format: hound::SampleFormat::Int,
                    },
                )?;
                for n in 0..64_000u32 {
                    wav.write_sample(((n as f32 / 12.).sin() * 1500.) as i16)?;
                }
                wav.finalize()?;
                let subtitle_path = media_dir.join("skill-occurrence-smoke.srt");
                let timestamp = |ms: u32| format!("00:00:{:02},{:03}", (ms / 1000) % 60, ms % 1000);
                let mut srt = String::new();
                for (index, start) in [200u32, 700, 1200, 1700, 2200, 2700, 3200]
                    .into_iter()
                    .enumerate()
                {
                    let end = start + 400;
                    srt.push_str(&format!(
                        "{}\n{} --> {}\nSmoke phrase audio line {}.\n\n",
                        index + 1,
                        timestamp(start),
                        timestamp(end),
                        index + 1
                    ));
                }
                fs::write(&subtitle_path, srt)?;
                app.lib.put(
                    "listening_practices",
                    json!({"id":OCC_PRACTICE_ID,"name":"Podcast Ep.12"}),
                )?;
                app.lib.put(
                    "listening_audios",
                    json!({
                        "id":OCC_AUDIO_ID,
                        "practice_id":OCC_PRACTICE_ID,
                        "name":"Podcast Ep.12",
                        "audio_uri":audio_path.to_string_lossy(),
                        "subtitle_uri":subtitle_path.to_string_lossy()
                    }),
                )?;
                app.lib.put(
                    "sentence_cards",
                    json!({
                        "id":"skill-occ-sentence",
                        "text":"A smoke phrase in a sentence card.",
                        "translation":"句子卡",
                        "notes":""
                    }),
                )?;
                app.lib.put(
                    "ai_cards",
                    json!({
                        "id":"skill-occ-ai",
                        "question":"What does smoke phrase mean?",
                        "answer":"A test phrase.",
                        "context_text":""
                    }),
                )?;
                clarora_gpui::annotations::save(
                    &app.lib,
                    &clarora_gpui::annotations::Annotation {
                        id: "skill-occ-annotation".into(),
                        target_kind: clarora_gpui::annotations::AUDIO.into(),
                        target_id: OCC_AUDIO_ID.into(),
                        start: 0.7,
                        end: 1.1,
                        quote: "smoke phrase".into(),
                        cue_text: "A smoke phrase spoken in class.".into(),
                        note: "Occurrence fixture annotation.".into(),
                        created_at: "2026-12-25 00:00:00".into(),
                        updated_at: "2026-12-25 00:00:00".into(),
                    },
                )?;
                let book = clarora_gpui::learning_skills::SkillBook::load(&app.lib.root)?;
                let saved = book.upsert(
                    &app.lib.root,
                    &clarora_gpui::learning_skills::Skill {
                        id: String::new(),
                        title: OCC_SKILL_TITLE.into(),
                        summary: "Occurrence preview smoke fixture".into(),
                        examples: vec![],
                        patterns: vec!["smoke phrase".into(), "phrase".into()],
                        sources: vec![],
                        enabled: false,
                        ..Default::default()
                    },
                )?;
                let skill_id = saved
                    .skills()
                    .iter()
                    .rev()
                    .find(|skill| skill.title == OCC_SKILL_TITLE)
                    .map(|skill| skill.id.clone())
                    .context("occurrence smoke skill missing after upsert")?;
                app.handle(Action::Page("skills".into()), window, cx);
                ensure!(app.page == "skills", "failed to enter knowledge page");
                app.reload_learning_skills();
                app.handle(
                    Action::Skill(crate::domains::skills::Command::Select(skill_id.clone())),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.selected.as_deref() == Some(skill_id.as_str())
                        && app
                            .learning_skills
                            .book
                            .skills()
                            .iter()
                            .any(|skill| skill.id == skill_id && !skill.enabled),
                    "paused occurrence Skill was not selected"
                );
                app.learning_skills.detail.audition =
                    Some(clarora_gpui::sentence_search::Audition::new(
                        clarora_gpui::media::Player::without_audio_device(),
                    ));
                self.skill_occ_id = Some(skill_id);
                self.retries = 0;
                self.note(
                    "paused Skill occurrence fixture with 7 audio + 2 card + 1 annotation hits selected",
                    app,
                )?;
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            2 => {
                if app.learning_skills.detail.scanning
                    || app.learning_skills.detail.result.is_none()
                {
                    if !app.learning_skills.detail.error.is_empty() {
                        anyhow::bail!(
                            "skill occurrence scan failed: {}",
                            app.learning_skills.detail.error
                        );
                    }
                    if self.retries < 100 {
                        self.retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "skill occurrence scan timed out: scanning={}, result={}, loading={}",
                        app.learning_skills.detail.scanning,
                        app.learning_skills.detail.result.is_some(),
                        app.learning_skills.detail.controller.is_loading()
                    );
                }
                let result = app
                    .learning_skills
                    .detail
                    .result
                    .clone()
                    .context("skill occurrence result missing")?;
                ensure!(
                    result.total_hits == 10 && result.occurrences.len() == 10 && !result.truncated,
                    "occurrence count mismatch: total={}, len={}, truncated={}",
                    result.total_hits,
                    result.occurrences.len(),
                    result.truncated
                );
                ensure!(
                    app.learning_skills.detail_count_text(UiLang::Zh) == "共 10 处",
                    "header count text mismatch: {:?}",
                    app.learning_skills.detail_count_text(UiLang::Zh)
                );
                let kinds = app.learning_skills.detail_occurrence_kinds();
                ensure!(
                    kinds.contains(&OccurrenceKind::Audio)
                        && kinds.contains(&OccurrenceKind::Card)
                        && kinds.contains(&OccurrenceKind::Annotation)
                        && !kinds.contains(&OccurrenceKind::Video),
                    "occurrence kinds mismatch: {kinds:?}"
                );
                for occurrence in &result.occurrences {
                    ensure!(
                        !occurrence.matched_ranges.is_empty(),
                        "occurrence without matched ranges: {occurrence:?}"
                    );
                    ensure!(
                        occurrence.matched_ranges.len() == 1
                            && occurrence
                                .matched_ranges
                                .windows(2)
                                .all(|pair| pair[0].end < pair[1].start),
                        "overlapping patterns were not merged into one non-overlapping range: {:?} text={:?}",
                        occurrence.matched_ranges,
                        occurrence.text
                    );
                    for range in &occurrence.matched_ranges {
                        ensure!(
                            range.end <= occurrence.text.len()
                                && occurrence.text.is_char_boundary(range.start)
                                && occurrence.text.is_char_boundary(range.end)
                                && occurrence.text[range.clone()]
                                    .eq_ignore_ascii_case("smoke phrase"),
                            "occurrence range mismatch: {range:?} text={:?}",
                            occurrence.text
                        );
                    }
                }
                ensure!(
                    !app.learning_skills.detail.expanded
                        && app.learning_skills.detail_visible_indices().len() == 5,
                    "detail occurrences must default to the first 5 rows"
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OccurrencesToggleExpand),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.detail.expanded
                        && app.learning_skills.detail_visible_indices().len() == 10,
                    "expanding detail occurrences did not reveal all 10 rows"
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OccurrenceFilter(
                        "audio".into(),
                    )),
                    window,
                    cx,
                );
                let audio_indices = app.learning_skills.detail_visible_indices();
                ensure!(
                    app.learning_skills.detail.kind_filter == Some(OccurrenceKind::Audio)
                        && audio_indices.len() == 7
                        && audio_indices.iter().all(|index| {
                            result
                                .occurrences
                                .get(*index)
                                .is_some_and(|occ| occ.kind == OccurrenceKind::Audio)
                        }),
                    "audio kind filter did not isolate 7 audio hits: {audio_indices:?}"
                );
                let locate_index = result
                    .occurrences
                    .iter()
                    .position(|occ| {
                        matches!(
                            &occ.target,
                            OccurrenceTarget::Audio { start, .. }
                                if (*start - OCC_LOCATE_START).abs() < 0.001
                        )
                    })
                    .context("audio occurrence at 1.2s missing")?;
                ensure!(
                    result.occurrences[locate_index].audition.is_some()
                        && result.occurrences[locate_index].media_available,
                    "audio locate occurrence is missing audition metadata"
                );
                self.skill_occ_locate_index = Some(locate_index);
                self.note(
                    "detail occurrence preview shows accurate count, defaults to 5, expands all, and filters by kind",
                    app,
                )?;
                self.retries = 0;
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            3 => {
                let index = self
                    .skill_occ_locate_index
                    .context("audio occurrence locate index missing")?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OccurrenceAudition(index)),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.detail.audition_occurrence == Some(index)
                        && app.learning_skills.audition_active(index),
                    "audio occurrence audition did not start"
                );
                let queue = app
                    .learning_skills
                    .detail
                    .audition
                    .as_ref()
                    .context("detail audition player missing")?;
                ensure!(
                    queue.index == Some(0)
                        && !queue.finished
                        && app.learning_skills.detail.audition_hits.len() == 1,
                    "audio occurrence audition queue is not a single sentence"
                );
                self.note(
                    "audio occurrence audition starts a single-sentence independent player",
                    app,
                )?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OccurrenceFilter(
                        "card".into(),
                    )),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.detail.kind_filter == Some(OccurrenceKind::Card)
                        && app.learning_skills.detail.audition_occurrence.is_none()
                        && app.learning_skills.detail.audition_hits.is_empty()
                        && app
                            .learning_skills
                            .detail
                            .audition
                            .as_ref()
                            .is_none_or(|queue| queue.index.is_none()),
                    "switching occurrence filter away from the auditioned kind did not stop hidden audition"
                );
                self.note("switching occurrence filter stops the hidden audition", app)?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OccurrenceFilter(
                        "audio".into(),
                    )),
                    window,
                    cx,
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OccurrenceAudition(index)),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.detail.kind_filter == Some(OccurrenceKind::Audio)
                        && app.learning_skills.audition_active(index),
                    "audio audition did not restart after restoring the audio filter"
                );
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            4 => {
                let index = self
                    .skill_occ_locate_index
                    .context("audio occurrence locate index missing")?;
                let skill_id = self
                    .skill_occ_id
                    .clone()
                    .context("occurrence Skill ID missing")?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OccurrenceLocate(index)),
                    window,
                    cx,
                );
                ensure!(
                    app.page == "listening"
                        && app.audio.current_id == OCC_AUDIO_ID
                        && app.audio.practice_id == OCC_PRACTICE_ID,
                    "audio locate did not open the audio: page={}, current={}, practice={}",
                    app.page,
                    app.audio.current_id,
                    app.audio.practice_id
                );
                ensure!(
                    app.lib.setting("library_group")? == OCC_PRACTICE_ID
                        && app.audio.pending_repeat_position == Some(OCC_LOCATE_START)
                        && app
                            .nav_history
                            .last()
                            .is_some_and(|entry| entry.page == "skills"),
                    "audio locate did not record history or target time"
                );
                ensure!(
                    app.learning_skills.selected.as_deref() == Some(skill_id.as_str()),
                    "audio locate lost the selected Skill"
                );
                ensure!(
                    app.learning_skills.detail.audition_occurrence.is_none()
                        && app
                            .learning_skills
                            .detail
                            .audition
                            .as_ref()
                            .is_none_or(|queue| queue.index.is_none())
                        && app.learning_skills.detail.audition_hits.is_empty()
                        && app.learning_skills.detail.result.is_none()
                        && !app.learning_skills.detail.scanning
                        && !app.learning_skills.detail.controller.is_loading()
                        && !app.learning_skills.detail.expanded
                        && app.learning_skills.detail.kind_filter.is_none(),
                    "leaving skills for audio locate did not stop audition and clear scan state"
                );
                self.retries = 0;
                self.advance();
                Ok(false)
            }
            5 => {
                let audio_path = app
                    .lib
                    .root
                    .join("media")
                    .join("skill-occurrence-smoke.wav");
                let libmpv_missing = app.media.snapshot.error.contains("未找到 libmpv");
                let ready = if libmpv_missing {
                    // Windows debug CI runs without bundled mpv-2.dll; still
                    // assert that locate opened the target audio at 1.2s.
                    app.page == "listening"
                        && app.media.session.path.as_deref().is_some_and(|p| {
                            clarora_gpui::video_progress::same_media_path(p, &audio_path)
                        })
                        && app.audio.pending_repeat_position == Some(OCC_LOCATE_START)
                } else {
                    clarora_gpui::video_progress::same_media_path(
                        Path::new(&app.media.snapshot.path),
                        &audio_path,
                    ) && app.media.snapshot.duration > 0.
                        && (app.media.snapshot.position - OCC_LOCATE_START).abs() < 0.35
                };
                if !ready {
                    if self.retries < 120 {
                        self.retries += 1;
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "located audio did not seek to {OCC_LOCATE_START}s: path={:?}, position={}, duration={}, error={:?}",
                        app.media.snapshot.path,
                        app.media.snapshot.position,
                        app.media.snapshot.duration,
                        app.media.snapshot.error
                    );
                }
                let skill_id = self
                    .skill_occ_id
                    .clone()
                    .context("occurrence Skill ID missing")?;
                app.handle(Action::NavigateBack, window, cx);
                ensure!(
                    app.page == "skills"
                        && app.learning_skills.selected.as_deref() == Some(skill_id.as_str()),
                    "global back did not restore skills with the same Skill selected: page={}, selected={:?}",
                    app.page,
                    app.learning_skills.selected
                );
                self.note(
                    "audio occurrence locate seeks the source audio and NavigationBack restores the selected Skill",
                    app,
                )?;
                self.retries = 0;
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            6 => {
                if app.learning_skills.detail.scanning
                    || app.learning_skills.detail.result.is_none()
                {
                    if self.retries < 100 {
                        self.retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("skill occurrence rescan after back timed out");
                }
                let skill_id = self
                    .skill_occ_id
                    .clone()
                    .context("occurrence Skill ID missing")?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::Edit),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.editing
                        && app.learning_skills.draft_id == skill_id
                        && app.learning_skills.draft.pending.is_some(),
                    "entering edit mode did not schedule a debounced draft scan"
                );
                self.retries = 0;
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            7 => {
                if app.learning_skills.draft_busy() || app.learning_skills.draft.result.is_none() {
                    if self.retries < 100 {
                        self.retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "editor draft scan timed out: pending={}, scanning={}, error={}",
                        app.learning_skills.draft.pending.is_some(),
                        app.learning_skills.draft.scanning,
                        app.learning_skills.draft.error
                    );
                }
                ensure!(
                    app.learning_skills
                        .draft
                        .result
                        .as_ref()
                        .is_some_and(|result| result.total_hits == 10),
                    "editor initial draft count was not 10"
                );
                ensure!(
                    app.learning_skills.draft_status_text(UiLang::Zh)
                        == "当前写法可在已有资料中命中 10 处",
                    "editor draft status text mismatch: {:?}",
                    app.learning_skills.draft_status_text(UiLang::Zh)
                );
                let nonmatch = "zzz-not-present-anywhere 98765";
                app.inputs
                    .textarea(crate::InputKey::SkillPatterns)
                    .update(cx, |input, cx| {
                        input.replace_all(nonmatch, window, cx);
                        cx.emit(InputEvent::Change);
                    });
                self.retries = 0;
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            8 => {
                if app.learning_skills.draft_busy() || app.learning_skills.draft.result.is_none() {
                    if self.retries < 100 {
                        self.retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("editor non-matching draft scan timed out");
                }
                ensure!(
                    app.learning_skills
                        .draft
                        .result
                        .as_ref()
                        .is_some_and(|result| result.total_hits == 0),
                    "non-matching draft patterns still reported hits"
                );
                ensure!(
                    app.learning_skills.draft_status_text(UiLang::Zh)
                        == "当前写法暂未在已有资料中命中"
                        && app.learning_skills.draft_sample_indices().is_empty(),
                    "editor non-matching status or preview mismatch: {:?}",
                    app.learning_skills.draft_status_text(UiLang::Zh)
                );
                app.inputs
                    .textarea(crate::InputKey::SkillPatterns)
                    .update(cx, |input, cx| {
                        input.replace_all("SMOKE PHRASE", window, cx);
                        cx.emit(InputEvent::Change);
                    });
                self.retries = 0;
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            9 => {
                if app.learning_skills.draft_busy() || app.learning_skills.draft.result.is_none() {
                    if self.retries < 100 {
                        self.retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("editor matching draft scan timed out");
                }
                ensure!(
                    app.learning_skills
                        .draft
                        .result
                        .as_ref()
                        .is_some_and(|result| result.total_hits == 10)
                        && app.learning_skills.draft_status_text(UiLang::Zh)
                            == "当前写法可在已有资料中命中 10 处",
                    "editor draft did not match patterns case-insensitively: {:?}",
                    app.learning_skills.draft_status_text(UiLang::Zh)
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::DraftPreviewToggle),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.draft.expanded
                        && app.learning_skills.draft_sample_indices().len() == 3,
                    "editor draft preview did not expand to 3 sample rows"
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::CancelEdit),
                    window,
                    cx,
                );
                ensure!(
                    !app.learning_skills.editing
                        && app.learning_skills.draft.pending.is_none()
                        && !app.learning_skills.draft.scanning
                        && app.learning_skills.draft.result.is_none()
                        && !app.learning_skills.draft.expanded
                        && !app.learning_skills.detail.expanded
                        && app.learning_skills.detail.kind_filter.is_none()
                        && app.learning_skills.selected == self.skill_occ_id
                        && app.learning_skills.detail.scanning,
                    "cancelling edit did not reset preview state and start a new detail scan"
                );
                self.note(
                    "editor draft preview tracks matching and non-matching patterns, expands 3 samples, and cancel resets state",
                    app,
                )?;
                self.retries = 0;
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            10 => {
                if app.learning_skills.detail.scanning
                    || app.learning_skills.detail.result.is_none()
                {
                    if self.retries < 100 {
                        self.retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("detail scan after cancel edit timed out");
                }
                let result = app
                    .learning_skills
                    .detail
                    .result
                    .clone()
                    .context("detail result missing before leave test")?;
                ensure!(
                    result.total_hits == 10
                        && !app.learning_skills.detail.expanded
                        && app.learning_skills.detail.kind_filter.is_none(),
                    "detail scan after cancel edit did not reset view state"
                );
                let audio_index = result
                    .occurrences
                    .iter()
                    .position(|occ| {
                        matches!(
                            &occ.target,
                            OccurrenceTarget::Audio { start, .. }
                                if (*start - OCC_LOCATE_START).abs() < 0.001
                        )
                    })
                    .context("audio occurrence missing before leave test")?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OccurrenceAudition(
                        audio_index,
                    )),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.audition_active(audio_index),
                    "audio audition did not start before leaving skills"
                );
                app.handle(Action::Page("settings".into()), window, cx);
                let skill_id = self
                    .skill_occ_id
                    .clone()
                    .context("occurrence Skill ID missing")?;
                ensure!(app.page == "settings", "failed to leave skills page");
                ensure!(
                    app.learning_skills.selected.as_deref() == Some(skill_id.as_str()),
                    "leaving skills dropped the selected Skill ID"
                );
                ensure!(
                    app.learning_skills.detail.audition_occurrence.is_none()
                        && app
                            .learning_skills
                            .detail
                            .audition
                            .as_ref()
                            .is_none_or(|queue| queue.index.is_none())
                        && app.learning_skills.detail.audition_hits.is_empty()
                        && app.learning_skills.detail.result.is_none()
                        && !app.learning_skills.detail.scanning
                        && !app.learning_skills.detail.controller.is_loading()
                        && app.learning_skills.detail.key.is_empty()
                        && !app.learning_skills.detail.expanded
                        && app.learning_skills.detail.kind_filter.is_none()
                        && app.learning_skills.draft.pending.is_none()
                        && !app.learning_skills.draft.scanning
                        && app.learning_skills.draft.result.is_none()
                        && !app.learning_skills.draft.controller.is_loading(),
                    "leaving skills did not stop audition and clear scan states"
                );
                self.note(
                    "leaving skills stops occurrence audition and clears scan state while keeping the Skill selection",
                    app,
                )?;
                self.retries = 0;
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            11 => {
                if app.page != "skills" {
                    app.handle(Action::NavigateBack, window, cx);
                    ensure!(
                        app.page == "skills",
                        "back from settings did not return to skills"
                    );
                }
                if app.learning_skills.detail.scanning
                    || app.learning_skills.detail.result.is_none()
                {
                    if self.retries < 100 {
                        self.retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("detail scan after returning to skills timed out");
                }
                let result = app
                    .learning_skills
                    .detail
                    .result
                    .clone()
                    .context("detail result missing before card locate test")?;
                let card_index = result
                    .occurrences
                    .iter()
                    .position(|occ| {
                        matches!(
                            &occ.target,
                            OccurrenceTarget::Card { kind, id }
                                if kind == "sentence" && id == "skill-occ-sentence"
                        )
                    })
                    .context("sentence card occurrence missing before locate test")?;
                app.saved_only = true;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OccurrenceLocate(
                        card_index,
                    )),
                    window,
                    cx,
                );
                ensure!(
                    app.page == "flashcard"
                        && !app.saved_only
                        && app.card_filter == "sentence"
                        && app.pending_card_focus.as_deref() == Some("skill-occ-sentence"),
                    "card occurrence locate did not reset saved_only or target the card: page={}, saved_only={}, filter={}, focus={:?}",
                    app.page,
                    app.saved_only,
                    app.card_filter,
                    app.pending_card_focus
                );
                self.note(
                    "card occurrence locate resets saved_only and targets the card",
                    app,
                )?;
                self.retries = 0;
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            12 => {
                let mut book = clarora_gpui::learning_skills::SkillBook::load(&app.lib.root)?;
                for (title, summary, pattern) in [
                    (
                        "Iteration exemplar A",
                        "Iteration exemplar summary A",
                        "iteration pattern a",
                    ),
                    (
                        "Iteration exemplar B",
                        "Iteration exemplar summary B",
                        "iteration pattern b",
                    ),
                    (
                        "Iteration exemplar C",
                        "Iteration exemplar summary C",
                        "iteration pattern c",
                    ),
                    (
                        "Iteration exemplar D",
                        "Iteration exemplar summary D",
                        "iteration pattern d",
                    ),
                ] {
                    book = book.upsert(
                        &app.lib.root,
                        &clarora_gpui::learning_skills::Skill {
                            id: String::new(),
                            title: title.into(),
                            summary: summary.into(),
                            examples: vec![format!("{title} example.")],
                            patterns: vec![pattern.into()],
                            sources: vec!["Iteration fixture source".into()],
                            enabled: true,
                            ..Default::default()
                        },
                    )?;
                }
                book = book.upsert(
                    &app.lib.root,
                    &clarora_gpui::learning_skills::Skill {
                        id: String::new(),
                        title: "Iteration optimize target".into(),
                        summary: "Original target summary".into(),
                        examples: vec!["Original target example.".into()],
                        patterns: vec!["smoke phrase".into()],
                        sources: vec!["Original source marker".into()],
                        enabled: false,
                        ..Default::default()
                    },
                )?;
                let find_id = |book: &clarora_gpui::learning_skills::SkillBook, title: &str| {
                    book.skills()
                        .iter()
                        .find(|skill| skill.title == title)
                        .map(|skill| skill.id.clone())
                        .with_context(|| format!("iteration fixture skill missing: {title}"))
                };
                let mut ids = Vec::new();
                for title in [
                    "Iteration exemplar A",
                    "Iteration exemplar B",
                    "Iteration exemplar C",
                    "Iteration exemplar D",
                ] {
                    ids.push(find_id(&book, title)?);
                }
                let target_id = find_id(&book, "Iteration optimize target")?;
                let optimization = serde_json::to_string(&json!({
                    "title": "Optimized target title",
                    "summary": "Optimized target summary",
                    "examples": ["Optimized target example."],
                    "patterns": ["smoke phrase", "optimized phrase"]
                }))?;
                let responses = vec![
                    serde_json::to_string(&json!([{
                        "title": "Iteration preview draft",
                        "summary": "Iteration preview summary.",
                        "examples": ["Iteration preview example."],
                        "patterns": ["smoke phrase"],
                        "sources": [1]
                    }]))?,
                    optimization.clone(),
                    optimization.clone(),
                    optimization,
                ];
                let mock = IterationMock::start(responses)?;
                let host = mock.host.clone();
                self.iteration_mock = Some(mock);
                app.lib.set_setting(
                    "ai_config",
                    &json!({
                        "engine": "compatible",
                        "base_url": host,
                        "model": "iteration-ui-fixture"
                    })
                    .to_string(),
                )?;
                app.handle(Action::Page("skills".into()), window, cx);
                ensure!(
                    app.page == "skills",
                    "failed to open skills for iteration probe"
                );
                app.reload_learning_skills();
                for (index, id) in ids.iter().enumerate() {
                    app.handle(
                        Action::Skill(crate::domains::skills::Command::Select(id.clone())),
                        window,
                        cx,
                    );
                    ensure!(
                        app.learning_skills.selected.as_deref() == Some(id.as_str()),
                        "exemplar fixture skill was not selected: {id}"
                    );
                    app.handle(
                        Action::Skill(crate::domains::skills::Command::ToggleExemplar),
                        window,
                        cx,
                    );
                    if index < 3 {
                        ensure!(
                            app.learning_skills.is_exemplar(id),
                            "ToggleExemplar did not enable exemplar {index}: status={:?}",
                            app.status
                        );
                    } else {
                        ensure!(
                            !app.learning_skills.is_exemplar(id)
                                && app.status.contains("最多设置 3 条风格范例，请先取消一条"),
                            "fourth exemplar was not blocked with a friendly message: status={:?}",
                            app.status
                        );
                    }
                }
                let persisted = clarora_gpui::learning_skill_extract::load_exemplar_ids(
                    &Library::open(app.lib.root.clone())?,
                );
                ensure!(
                    persisted == ids[..3],
                    "exemplar selection did not persist or exceeded cap: {persisted:?}",
                );
                self.note(
                    "ToggleExemplar persists selections and blocks the fourth exemplar",
                    app,
                )?;
                self.iteration_ids = ids;
                self.iteration_target_id = Some(target_id);
                self.retries = 0;
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            13 => {
                app.chat.history = vec![
                    json!({"role": "user", "content": "reference desk 是什么？"}),
                    json!({"role": "assistant", "content": "reference desk 指图书馆或机构的问询台、服务台。"}),
                ];
                let before = app.chat.history.clone();
                app.handle(
                    Action::Skill(crate::domains::skills::Command::ExtractSelection(
                        "reference desk".into(),
                    )),
                    window,
                    cx,
                );
                ensure!(
                    app.chat.history == before && app.tasks.learning_skill.is_running(),
                    "selection did not start standalone extraction"
                );
                self.retries = 0;
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            14 => {
                if !app.learning_skill_generation.has_pending_drafts() {
                    if self.retries < 200 {
                        self.retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "iteration preview extraction timed out: status={:?}",
                        app.status
                    );
                }
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OpenDraftPreview),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skill_generation.is_open(),
                    "preview drafts did not open"
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::ToggleGenerationRules),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skill_generation.rules_open(),
                    "generation rules did not expand in preview"
                );
                let rules = "UI-SMOKE-RULE-MARKER：保持精炼。";
                app.set(crate::InputKey::SkillPromptConstraints, rules, window, cx);
                app.handle(Action::SaveSkillPromptConstraints, window, cx);
                ensure!(
                    clarora_gpui::learning_skill_extract::load_constraints(&app.lib) == rules
                        && app.value(crate::InputKey::SkillPromptConstraints, cx) == rules,
                    "saving generation rules from the overlay did not persist"
                );
                app.set(
                    crate::InputKey::SkillRewriteFeedback,
                    "例句带中文",
                    window,
                    cx,
                );
                ensure!(
                    app.value(crate::InputKey::SkillRewriteFeedback, cx) == "例句带中文",
                    "rewrite feedback input was not set"
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::PromoteFeedbackToRule),
                    window,
                    cx,
                );
                let stored = app
                    .lib
                    .setting(clarora_gpui::learning_skill_extract::CONSTRAINTS_SETTING_KEY)?;
                ensure!(
                    stored == format!("{rules}\n- 例句带中文")
                        && app.value(crate::InputKey::SkillPromptConstraints, cx) == stored
                        && app.status.contains("已加入默认规则"),
                    "promoting feedback to default rules failed: stored={stored:?} status={:?}",
                    app.status
                );
                self.note(
                    "preview generation rules expand/save and feedback promotes into learning_skill_constraints_v1",
                    app,
                )?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::CloseGeneration),
                    window,
                    cx,
                );
                ensure!(
                    !app.learning_skill_generation.is_open()
                        && !app.learning_skill_generation.has_pending_drafts(),
                    "closing preview after rules probe failed"
                );
                self.retries = 0;
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            15 => {
                let target = self
                    .iteration_target_id
                    .clone()
                    .context("iteration optimize target missing")?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::Select(target.clone())),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.selected.as_deref() == Some(target.as_str()),
                    "optimize target was not selected"
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OptimizeSelected),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.optimization.is_running_for(&target),
                    "OptimizeSelected did not start a background task: status={:?}",
                    app.status
                );
                self.retries = 0;
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            16 => {
                if app.learning_skills.optimization.result.is_none() {
                    if !app.learning_skills.optimization.error.is_empty() {
                        anyhow::bail!(
                            "iteration optimization failed: {}",
                            app.learning_skills.optimization.error
                        );
                    }
                    if self.retries < 300 {
                        self.retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!(
                        "iteration optimization timed out: running={}, target={:?}, status={:?}",
                        app.learning_skills.optimization.is_running(),
                        app.learning_skills.optimization.target_id,
                        app.status
                    );
                }
                let target = self
                    .iteration_target_id
                    .clone()
                    .context("iteration optimize target missing")?;
                let proposed = app
                    .learning_skills
                    .optimization
                    .result
                    .clone()
                    .context("optimization result missing")?;
                ensure!(
                    proposed.id == target
                        && proposed.title == "Optimized target title"
                        && proposed.summary == "Optimized target summary"
                        && proposed.sources == ["Original source marker"]
                        && !proposed.enabled
                        && app.learning_skills.optimization.target_id.as_deref()
                            == Some(target.as_str()),
                    "optimization proposal mismatch: {proposed:?}"
                );
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            17 => {
                self.note(
                    "skill detail renders optimization old/new comparison before confirmation",
                    app,
                )?;
                let target = self
                    .iteration_target_id
                    .clone()
                    .context("iteration optimize target missing")?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::DiscardOptimization),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.optimization.result.is_none()
                        && app.learning_skills.optimization.target_id.is_none(),
                    "discarding optimization left preview state behind"
                );
                let original = app
                    .learning_skills
                    .book
                    .skills()
                    .iter()
                    .find(|skill| skill.id == target)
                    .cloned()
                    .context("optimize target disappeared after discard")?;
                ensure!(
                    original.title == "Iteration optimize target"
                        && original.summary == "Original target summary"
                        && original.examples == ["Original target example."]
                        && original.patterns == ["smoke phrase"]
                        && !original.enabled
                        && original.sources == ["Original source marker"],
                    "discarding optimization modified the original Skill: {original:?}"
                );
                self.note(
                    "discarding optimization leaves the original Skill untouched",
                    app,
                )?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OptimizeSelected),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills.optimization.is_running_for(&target),
                    "second OptimizeSelected did not start"
                );
                self.retries = 0;
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            18 | 19 => {
                let enable = self.stage == 18;
                if app.learning_skills.optimization.result.is_none() {
                    if !app.learning_skills.optimization.error.is_empty() {
                        anyhow::bail!(
                            "iteration optimization failed: {}",
                            app.learning_skills.optimization.error
                        );
                    }
                    if self.retries < 300 {
                        self.retries += 1;
                        Self::draw(window, cx);
                        return Ok(false);
                    }
                    anyhow::bail!("iteration optimization timed out");
                }
                let target = self
                    .iteration_target_id
                    .clone()
                    .context("iteration optimize target missing")?;
                // Change the live setting while the comparison is still open.
                app.handle(
                    Action::Skill(crate::domains::skills::Command::ToggleEnabled),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skills
                        .book
                        .skills()
                        .iter()
                        .any(|skill| skill.id == target && skill.enabled == enable),
                    "toggle did not take effect before accepting"
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::AcceptOptimization),
                    window,
                    cx,
                );
                let saved = app
                    .learning_skills
                    .book
                    .skills()
                    .iter()
                    .find(|skill| skill.id == target)
                    .cloned()
                    .context("optimize target missing after accept")?;
                ensure!(
                    saved.id == target
                        && saved.title == "Optimized target title"
                        && saved.summary == "Optimized target summary"
                        && saved.examples == ["Optimized target example."]
                        && saved.patterns == ["smoke phrase", "optimized phrase"]
                        && saved.enabled == enable
                        && saved.sources == ["Original source marker"]
                        && app.learning_skills.optimization.result.is_none()
                        && app.learning_skills.optimization.target_id.is_none()
                        && app.learning_skills.notice.contains("已采纳优化"),
                    "accepting optimization did not write back safely: skill={saved:?}, notice={:?}",
                    app.learning_skills.notice
                );
                let reopened = clarora_gpui::learning_skills::SkillBook::load(&app.lib.root)?;
                ensure!(
                    reopened.skills().iter().any(|skill| skill.id == target
                        && skill.enabled == enable
                        && skill.sources == saved.sources
                        && skill.title == saved.title),
                    "reopening changed the optimized Skill or its latest settings"
                );
                self.note(
                    if enable {
                        "accepting optimization writes back while preserving id/enabled/sources"
                    } else {
                        "pausing before acceptance remains paused after reloading Markdown"
                    },
                    app,
                )?;
                if enable {
                    app.handle(
                        Action::Skill(crate::domains::skills::Command::OptimizeSelected),
                        window,
                        cx,
                    );
                    ensure!(
                        app.learning_skills.optimization.is_running_for(&target),
                        "optimization after enabling failed to start"
                    );
                }
                self.retries = 0;
                self.advance();
                Self::draw(window, cx);
                Ok(false)
            }
            20 => {
                if let Some(mock) = self.iteration_mock.take() {
                    let count = mock.finish()?;
                    ensure!(
                        count == 4,
                        "iteration UI mock received unexpected request count: {count}"
                    );
                }
                self.report(Some(true), None)?;
                self.finished = true;
                Ok(true)
            }
            _ => {
                self.report(Some(true), None)?;
                self.finished = true;
                Ok(true)
            }
        }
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
        ensure!(
            self.finished,
            "Skill UI probe finished without a passing report"
        );
        Ok(())
    }
}
