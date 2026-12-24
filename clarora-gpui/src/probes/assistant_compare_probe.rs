//! Hidden-window native acceptance for dual-model comparison: two explicit
//! profiles, interleaved streaming, per-side failure/cancel, SQLite persistence,
//! primary-answer switching, and wide/narrow comparison layout.
use crate::*;
use clarora_gpui::assistant::{self, ComparisonSide, Reference};
use clarora_gpui::data::Library;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone)]
struct Gate(Arc<(Mutex<bool>, Condvar)>);

impl Gate {
    fn new() -> Self {
        Self(Arc::new((Mutex::new(false), Condvar::new())))
    }
    fn open(&self) {
        let (lock, cv) = &*self.0;
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
        cv.notify_all();
    }
    fn wait(&self) {
        let (lock, cv) = &*self.0;
        let mut open = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !*open {
            open = cv.wait(open).unwrap_or_else(|e| e.into_inner());
        }
    }
}

#[derive(Clone)]
enum ResponsePlan {
    Sse {
        reasoning: Option<String>,
        pieces: Vec<String>,
        hold_after: usize,
        gate: Option<Gate>,
    },
    Error {
        status: u16,
        message: String,
    },
}

#[derive(Clone)]
struct RecordedRequest {
    path: String,
    authorization: String,
    body: Value,
}

struct FixtureState {
    plans: BTreeMap<String, VecDeque<ResponsePlan>>,
    recorded: Vec<RecordedRequest>,
    errors: Vec<String>,
}

struct CompareFixture {
    host: String,
    address: String,
    state: Arc<Mutex<FixtureState>>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl CompareFixture {
    fn start() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?.to_string();
        let host = format!("http://{address}");
        let state = Arc::new(Mutex::new(FixtureState {
            plans: BTreeMap::new(),
            recorded: Vec::new(),
            errors: Vec::new(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (state_worker, stop_worker) = (state.clone(), stop.clone());
        let worker = thread::spawn(move || {
            while !stop_worker.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let state = state_worker.clone();
                        thread::spawn(move || {
                            let _ = handle_request(stream, state);
                        });
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            host,
            address,
            state,
            stop,
            worker: Some(worker),
        })
    }
    fn enqueue(&self, side: &str, plan: ResponsePlan) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .plans
            .entry(side.into())
            .or_default()
            .push_back(plan);
    }
    fn recorded(&self) -> Vec<RecordedRequest> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .recorded
            .clone()
    }
    fn take_errors(&self) -> Vec<String> {
        std::mem::take(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()).errors)
    }
    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(&self.address);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for CompareFixture {
    fn drop(&mut self) {
        self.stop();
    }
}

fn write_chunk(stream: &mut TcpStream, bytes: &[u8]) -> std::io::Result<()> {
    write!(stream, "{:X}\r\n", bytes.len())?;
    stream.write_all(bytes)?;
    stream.write_all(b"\r\n")?;
    stream.flush()
}

fn send_event(stream: &mut TcpStream, value: &Value) -> std::io::Result<()> {
    let line = format!(
        "data: {}\n\n",
        serde_json::to_string(value).expect("event serializes")
    );
    write_chunk(stream, line.as_bytes())
}

fn handle_request(mut stream: TcpStream, state: Arc<Mutex<FixtureState>>) -> Result<()> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let mut input = vec![];
    let mut block = [0u8; 16384];
    let split = loop {
        let count = stream.read(&mut block)?;
        ensure!(count > 0, "compare fixture request closed");
        input.extend_from_slice(&block[..count]);
        ensure!(
            input.len() < 4 * 1024 * 1024,
            "compare fixture request too large"
        );
        if let Some(index) = input.windows(4).position(|window| window == b"\r\n\r\n") {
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
        let count = stream.read(&mut block)?;
        ensure!(count > 0, "compare fixture body closed");
        input.extend_from_slice(&block[..count]);
    }
    let body: Value = serde_json::from_slice(&input[split..split + length])?;
    let path = headers
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("")
        .to_string();
    let authorization = headers
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim()
                .eq_ignore_ascii_case("authorization")
                .then(|| value.trim().to_string())
        })
        .unwrap_or_default();
    let side = if path.starts_with("/a/") {
        "a"
    } else if path.starts_with("/b/") {
        "b"
    } else {
        "unknown"
    };
    let plan = {
        let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
        state.recorded.push(RecordedRequest {
            path: path.clone(),
            authorization,
            body,
        });
        state
            .plans
            .get_mut(side)
            .and_then(|plans| plans.pop_front())
    };
    let Some(plan) = plan else {
        let message = format!("no fixture plan for {side} {path}");
        state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .errors
            .push(message.clone());
        let body = json!({"error":{"message":message}}).to_string();
        let _ = write!(
            stream,
            "HTTP/1.1 500 Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        return Ok(());
    };
    match plan {
        ResponsePlan::Error { status, message } => {
            let body = json!({"error":{"message": message}}).to_string();
            let _ = write!(
                stream,
                "HTTP/1.1 {status} Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.flush();
        }
        ResponsePlan::Sse {
            reasoning,
            pieces,
            hold_after,
            gate,
        } => {
            let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
            if stream.write_all(header.as_bytes()).is_err() {
                return Ok(());
            }
            let _ = stream.flush();
            if let Some(reasoning) = reasoning
                && send_event(
                    &mut stream,
                    &json!({"choices":[{"delta":{"reasoning_content":reasoning},"finish_reason":null}]}),
                )
                .is_err()
            {
                return Ok(());
            }
            for (index, piece) in pieces.iter().enumerate() {
                if index == hold_after
                    && let Some(gate) = &gate
                {
                    gate.wait();
                }
                if send_event(
                    &mut stream,
                    &json!({"choices":[{"delta":{"content":piece},"finish_reason":null}]}),
                )
                .is_err()
                {
                    return Ok(());
                }
            }
            if hold_after == pieces.len()
                && let Some(gate) = &gate
            {
                gate.wait();
            }
            if send_event(
                &mut stream,
                &json!({"choices":[{"delta":{},"finish_reason":"stop"}]}),
            )
            .is_err()
            {
                return Ok(());
            }
            if write_chunk(&mut stream, b"data: [DONE]\n\n").is_err() {
                return Ok(());
            }
            let _ = stream.write_all(b"0\r\n\r\n");
            let _ = stream.flush();
        }
    }
    Ok(())
}

fn fixture_slot() -> &'static Mutex<Option<CompareFixture>> {
    static SLOT: OnceLock<Mutex<Option<CompareFixture>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

pub(crate) fn prepare(out: &Path) -> Result<Library> {
    fs::create_dir_all(out)?;
    let lib = Library::open(out.join("library"))?;
    lib.set_setting("last_page", "flashcard")?;
    lib.set_setting("navigation_open", "true")?;
    lib.set_setting("assistant_open", "true")?;
    let fixture = CompareFixture::start()?;
    let a = ai::save_profile(
        &lib,
        "对比模型 A",
        ai::Config {
            base_url: format!("{}/a/v1", fixture.host),
            model: "model-a".into(),
            ..Default::default()
        },
        "key-a",
    )?;
    let b = ai::save_profile(
        &lib,
        "对比模型 B",
        ai::Config {
            base_url: format!("{}/b/v1", fixture.host),
            model: "model-b".into(),
            ..Default::default()
        },
        "key-b",
    )?;
    ensure!(a.id != b.id, "fixture profiles share an id");
    ai::select_profile(&lib, &a.id)?;
    *fixture_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(fixture);
    Ok(lib)
}

pub(crate) struct Probe {
    out: PathBuf,
    started: Instant,
    stage: usize,
    cases: Vec<Value>,
    fixture: CompareFixture,
    profile_a: String,
    profile_b: String,
    gate_round1_a: Option<Gate>,
    gate_round1_b: Option<Gate>,
    gate_cancel_a: Option<Gate>,
    gate_cancel_b: Option<Gate>,
    clipboard: Option<Option<ClipboardItem>>,
    draw_requests: u32,
}

impl Probe {
    pub(crate) fn new(out: &Path) -> Self {
        let fixture = fixture_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .expect("comparison fixture must be prepared");
        Self {
            out: out.to_path_buf(),
            started: Instant::now(),
            stage: 0,
            cases: vec![],
            fixture,
            profile_a: "对比模型 A".into(),
            profile_b: "对比模型 B".into(),
            gate_round1_a: None,
            gate_round1_b: None,
            gate_cancel_a: None,
            gate_cancel_b: None,
            clipboard: None,
            draw_requests: 0,
        }
    }
    fn report(&self, passed: Option<bool>, error: Option<String>) -> Result<()> {
        fs::write(
            self.out.join("assistant-compare-report.json"),
            serde_json::to_vec_pretty(&json!({
                "passed": passed,
                "error": error,
                "stage": self.stage,
                "elapsed_ms": self.started.elapsed().as_millis(),
                "cases": self.cases,
                "actual_appview_handlers": true,
                "isolated_sqlite": true,
                "hidden_window": true,
                "physical_input_verified": false,
                "independent_review": false
            }))?,
        )?;
        Ok(())
    }
    fn note(&mut self, name: &str, app: &AppView, details: Value) -> Result<()> {
        self.cases.push(json!({
            "case": name,
            "passed": true,
            "stage": self.stage,
            "page": app.page,
            "details": details
        }));
        self.report(None, None)
    }
    fn advance(&mut self) {
        self.stage += 1;
    }
    fn request_draw(window: &Window, cx: &mut Context<AppView>) {
        cx.notify();
        let handle = window.window_handle();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                window.draw(cx).clear(cx);
            });
        });
    }
    fn wait_for(&mut self, condition: impl FnOnce() -> bool, label: &str) -> Result<bool> {
        if condition() {
            Ok(true)
        } else {
            ensure!(
                self.started.elapsed() < Duration::from_secs(55),
                "assistant compare timeout while waiting for {label} at stage {}",
                self.stage
            );
            Ok(false)
        }
    }
    fn set_question_and_references(
        &self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
        question: &str,
        reference: Option<&str>,
    ) -> Result<()> {
        app.assistant.references = reference
            .map(|text| {
                vec![Reference {
                    text: text.into(),
                    ..Default::default()
                }]
            })
            .unwrap_or_default();
        app.assistant.draft_initialized = true;
        app.persist_assistant_references()?;
        app.set(crate::InputKey::Question, question, window, cx);
        Ok(())
    }
    fn verify_request(request: &RecordedRequest, side: &str, model: &str, key: &str) -> Result<()> {
        ensure!(
            request.path == format!("/{side}/v1/chat/completions"),
            "request path did not route to side {side}: {}",
            request.path
        );
        ensure!(
            request.authorization == format!("Bearer {key}"),
            "request key mismatch for side {side}: {}",
            request.authorization
        );
        ensure!(
            request.body["model"] == model,
            "request model mismatch for side {side}: {}",
            request.body["model"]
        );
        ensure!(
            request.body["stream"] == true,
            "comparison request did not ask for streaming for side {side}"
        );
        Ok(())
    }
    fn check(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        ensure!(
            self.started.elapsed() < Duration::from_secs(60),
            "assistant compare timeout at stage {}",
            self.stage
        );
        match self.stage {
            0 => {
                let viewport = window.viewport_size();
                if viewport.width < px(1100.) {
                    window.resize(size(px(1280.), px(860.)));
                    Self::request_draw(window, cx);
                    return Ok(false);
                }
                if app.chat.is_loading()
                    || app.chat.context != app.chat_context_key(cx)
                    || app.data.ai_profiles.len() != 2
                    || !app.assistant_open
                    || !app.assistant.enabled
                {
                    return Ok(false);
                }
                let profiles = ai::list_profiles(&app.lib)?;
                let a = profiles
                    .iter()
                    .find(|profile| profile.name == "对比模型 A")
                    .context("fixture profile A missing")?;
                let b = profiles
                    .iter()
                    .find(|profile| profile.name == "对比模型 B")
                    .context("fixture profile B missing")?;
                self.profile_a = a.id.clone();
                self.profile_b = b.id.clone();
                ensure!(
                    ai::profiles(&app.lib)?.1 == a.id,
                    "fixture active profile is not A"
                );
                ensure!(
                    !app.assistant.compare.enabled
                        && app.chat.history.is_empty()
                        && self.fixture.recorded().is_empty(),
                    "comparison started enabled or sent automatically"
                );
                self.note(
                    "isolated library starts in global assistant single-model mode",
                    app,
                    json!({"profiles":profiles.len(),"history":app.chat.history.len()}),
                )?;
                self.advance();
            }
            1 => {
                app.handle(Action::AssistantCompareToggle, window, cx);
                let preference = assistant::load_compare_preference(&app.lib);
                ensure!(
                    app.assistant.compare.enabled
                        && preference == app.assistant.compare
                        && preference.a == format!("api:{}", self.profile_a)
                        && preference.b == format!("api:{}", self.profile_b),
                    "compare toggle did not persist default A/B targets: state={:?} stored={preference:?}",
                    app.assistant.compare
                );
                ensure!(
                    ai::profiles(&app.lib)?.1 == self.profile_a,
                    "enabling comparison changed the active single model"
                );
                ensure!(
                    self.fixture.recorded().is_empty()
                        && !app.tasks.foreground.is_running()
                        && app.chat.history.is_empty(),
                    "enabling comparison auto-sent a request"
                );
                self.note(
                    "comparison is explicitly enabled, persists A/B, and never auto-sends or switches models",
                    app,
                    json!({"stored":preference}),
                )?;
                // Exercise the selection handler through a swap and restore.
                app.handle(
                    Action::AssistantCompareTarget(
                        ComparisonSide::A,
                        format!("api:{}", self.profile_b),
                    ),
                    window,
                    cx,
                );
                ensure!(
                    app.assistant.compare.a == format!("api:{}", self.profile_b)
                        && app.assistant.compare.b == format!("api:{}", self.profile_a),
                    "selecting the other side's target did not swap A/B"
                );
                app.handle(
                    Action::AssistantCompareTarget(
                        ComparisonSide::A,
                        format!("api:{}", self.profile_a),
                    ),
                    window,
                    cx,
                );
                ensure!(
                    app.assistant.compare.a == format!("api:{}", self.profile_a)
                        && app.assistant.compare.b == format!("api:{}", self.profile_b)
                        && assistant::load_compare_preference(&app.lib) == app.assistant.compare,
                    "restoring A/B targets did not persist"
                );
                self.advance();
            }
            2 => {
                self.set_question_and_references(
                    app,
                    window,
                    cx,
                    "对比问题一",
                    Some("The bread is baked fresh every morning."),
                )?;
                let gate_a = Gate::new();
                let gate_b = Gate::new();
                self.fixture.enqueue(
                    "a",
                    ResponsePlan::Sse {
                        reasoning: Some("A-thinking".into()),
                        pieces: vec!["A-first".into(), " + A-second".into()],
                        hold_after: 1,
                        gate: Some(gate_a.clone()),
                    },
                );
                self.fixture.enqueue(
                    "b",
                    ResponsePlan::Sse {
                        reasoning: Some("B-thinking".into()),
                        pieces: vec!["B-first".into(), " + B-second".into()],
                        hold_after: 1,
                        gate: Some(gate_b.clone()),
                    },
                );
                self.gate_round1_a = Some(gate_a);
                self.gate_round1_b = Some(gate_b);
                let recorded_before = self.fixture.recorded().len();
                ensure!(
                    recorded_before == 0,
                    "fixture unexpectedly recorded requests"
                );
                app.handle(Action::Chat, window, cx);
                let comparison = app
                    .chat
                    .comparison
                    .as_ref()
                    .context("comparison streaming state missing")?;
                ensure!(
                    app.chat.running
                        && app.tasks.foreground.is_running()
                        && comparison.a.model.model == "model-a"
                        && comparison.b.model.model == "model-b"
                        && app.assistant.pending.is_some(),
                    "comparison request did not start both streaming columns"
                );
                self.note(
                    "both model targets start as one shared comparison turn",
                    app,
                    json!({"a":comparison.a.model,"b":comparison.b.model}),
                )?;
                self.advance();
            }
            3 => {
                let ready = app.chat.comparison.as_ref().is_some_and(|comparison| {
                    comparison.a.content == "A-first"
                        && comparison.a.reasoning == "A-thinking"
                        && comparison.b.content == "B-first"
                        && comparison.b.reasoning == "B-thinking"
                }) && self.fixture.recorded().len() == 2;
                if !self.wait_for(|| ready, "both first streaming chunks")? {
                    return Ok(false);
                }
                let recorded = self.fixture.recorded();
                let ra = &recorded[0];
                let rb = &recorded[1];
                let (a_req, b_req) = if ra.path.starts_with("/a/") {
                    (ra, rb)
                } else {
                    (rb, ra)
                };
                Self::verify_request(a_req, "a", "model-a", "key-a")?;
                Self::verify_request(b_req, "b", "model-b", "key-b")?;
                ensure!(
                    a_req.body["messages"] == b_req.body["messages"],
                    "the two models did not receive identical messages"
                );
                let messages = a_req.body["messages"]
                    .as_array()
                    .context("request messages missing")?;
                ensure!(
                    messages.len() == 2
                        && messages[1]["content"].as_str().is_some_and(|content| {
                            content.contains("对比问题一")
                                && content.contains("<reference group=\"1\">")
                                && content.contains("The bread is baked fresh every morning.")
                        }),
                    "shared messages missing question/reference: {messages:?}"
                );
                let comparison = app
                    .chat
                    .comparison
                    .as_ref()
                    .context("comparison state missing")?;
                ensure!(
                    !comparison.a.finished
                        && !comparison.b.finished
                        && app.chat.output == "A-first",
                    "streaming columns were not independently partial: {comparison:?}, output={}",
                    app.chat.output
                );
                self.gate_round1_b
                    .as_ref()
                    .context("round1 gate B missing")?
                    .open();
                self.note(
                    "round one sends identical question/reference/history to two distinct authenticated targets",
                    app,
                    json!({
                        "a_path":a_req.path,"b_path":b_req.path,
                        "a_key":a_req.authorization,"b_key":b_req.authorization,
                        "a_model":a_req.body["model"],"b_model":b_req.body["model"],
                        "message_count":messages.len()
                    }),
                )?;
                self.advance();
            }
            4 => {
                let ready = app.chat.comparison.as_ref().is_some_and(|comparison| {
                    comparison.b.finished
                        && comparison.b.content == "B-first + B-second"
                        && !comparison.a.finished
                        && comparison.a.content == "A-first"
                }) && app.chat.running;
                if !self.wait_for(|| ready, "B finish while A stays held")? {
                    return Ok(false);
                }
                let comparison = app
                    .chat
                    .comparison
                    .as_ref()
                    .context("comparison state missing")?;
                ensure!(
                    comparison.a.content == "A-first"
                        && comparison.b.content == "B-first + B-second"
                        && comparison.a.reasoning == "A-thinking"
                        && comparison.b.reasoning == "B-thinking",
                    "interleaved B completion contaminated A: {comparison:?}"
                );
                self.gate_round1_a
                    .as_ref()
                    .context("round1 gate A missing")?
                    .open();
                self.note(
                    "interleaved streaming keeps each column independent while the other side is still open",
                    app,
                    json!({"a":comparison.a.content,"b":comparison.b.content}),
                )?;
                self.advance();
            }
            5 => {
                let ready = !app.tasks.foreground.is_running()
                    && !app.chat.running
                    && app.assistant.pending.is_none()
                    && app.chat.history.len() == 2
                    && app.chat.output == "A-first + A-second";
                if !self.wait_for(|| ready, "round one persisted and refreshed")? {
                    return Ok(false);
                }
                let history = &app.chat.history;
                ensure!(
                    history[0]["role"] == "user"
                        && history[0]["content"] == "对比问题一"
                        && assistant::references(&history[0])[0].text
                            == "The bread is baked fresh every morning.",
                    "saved user turn missing question or reference"
                );
                ensure!(
                    history[1]["role"] == "assistant"
                        && history[1]["content"] == "A-first + A-second"
                        && history[1]["reasoning_content"] == "A-thinking",
                    "assistant message did not mirror primary A: {}",
                    history[1]
                );
                let comparison = assistant::Comparison::from_message(&history[1])
                    .context("comparison metadata missing from saved message")?;
                ensure!(
                    comparison.primary == ComparisonSide::A
                        && comparison.a.content == "A-first + A-second"
                        && comparison.a.reasoning == "A-thinking"
                        && comparison.b.content == "B-first + B-second"
                        && comparison.b.reasoning == "B-thinking"
                        && comparison.a.error.is_empty()
                        && comparison.b.error.is_empty()
                        && comparison.a.model.name == "对比模型 A"
                        && comparison.a.model.model == "model-a"
                        && comparison.b.model.name == "对比模型 B"
                        && comparison.b.model.model == "model-b",
                    "saved comparison metadata mismatch: {comparison:?}"
                );
                ensure!(
                    app.assistant.error.is_empty()
                        && app.value(crate::InputKey::Question, cx).is_empty()
                        && app.assistant.references.is_empty(),
                    "successful comparison did not clear composer or left an error"
                );
                let reopened = Library::open(app.lib.root.clone())?;
                let session =
                    clarora_gpui::chat_store::get(&reopened, assistant::CONTEXT, &app.chat.id)?
                        .context("comparison session missing from reopened SQLite")?;
                ensure!(
                    session.messages == app.chat.history,
                    "reopened SQLite lost comparison messages"
                );
                self.note(
                    "successful comparison persists primary content/reasoning plus comparison JSON without schema changes",
                    app,
                    json!({"turn":1,"session":app.chat.id,"comparison":comparison}),
                )?;
                app.sync_assistant_history(cx);
                Self::request_draw(window, cx);
                self.draw_requests = 0;
                self.advance();
            }
            6 => {
                let viewport = window.viewport_size();
                ensure!(
                    viewport.width >= px(1100.),
                    "wide comparison window shrank unexpectedly: {viewport:?}"
                );
                let Some((a_bounds, b_bounds)) = app
                    .assistant
                    .history_view
                    .as_ref()
                    .and_then(|view| view.read(cx).comparison_column_bounds(1))
                else {
                    self.draw_requests += 1;
                    ensure!(
                        self.draw_requests < 40,
                        "wide comparison columns never painted"
                    );
                    app.sync_assistant_history(cx);
                    Self::request_draw(window, cx);
                    return Ok(false);
                };
                ensure!(
                    app.assistant_width >= 1000.
                        && a_bounds.left() < b_bounds.left()
                        && a_bounds.right() <= b_bounds.left() + px(2.)
                        && a_bounds.top() < b_bounds.bottom()
                        && b_bounds.top() < a_bounds.bottom()
                        && a_bounds.size.width >= px(450.)
                        && b_bounds.size.width >= px(450.),
                    "wide comparison did not lay out side by side at single-model width: A={a_bounds:?}, B={b_bounds:?}"
                );
                self.note(
                    "wide answer area renders comparison A/B side by side",
                    app,
                    json!({"viewport":{"width":f32::from(viewport.width)},"assistant_width":app.assistant_width,"a":bounds_json(a_bounds),"b":bounds_json(b_bounds)}),
                )?;
                self.clipboard = Some(cx.read_from_clipboard());
                cx.write_to_clipboard(ClipboardItem::new_string("before-copy".into()));
                app.handle(
                    Action::AssistantCopy("A-first + A-second".into()),
                    window,
                    cx,
                );
                ensure!(
                    cx.read_from_clipboard()
                        .and_then(|item| item.text())
                        .as_deref()
                        == Some("A-first + A-second"),
                    "column A copy did not write its own answer"
                );
                app.handle(
                    Action::AssistantCopy("B-first + B-second".into()),
                    window,
                    cx,
                );
                ensure!(
                    cx.read_from_clipboard()
                        .and_then(|item| item.text())
                        .as_deref()
                        == Some("B-first + B-second"),
                    "column B copy did not write its own answer"
                );
                window.resize(size(px(600.), px(860.)));
                app.sync_assistant_history(cx);
                Self::request_draw(window, cx);
                self.draw_requests = 0;
                self.advance();
            }
            7 => {
                let viewport = window.viewport_size();
                if viewport.width > px(620.) {
                    return Ok(false);
                }
                let Some((a_bounds, b_bounds)) = app
                    .assistant
                    .history_view
                    .as_ref()
                    .and_then(|view| view.read(cx).comparison_column_bounds(1))
                else {
                    self.draw_requests += 1;
                    ensure!(
                        self.draw_requests < 40,
                        "stacked comparison columns never painted"
                    );
                    app.sync_assistant_history(cx);
                    Self::request_draw(window, cx);
                    return Ok(false);
                };
                ensure!(
                    a_bounds.top() < b_bounds.top()
                        && a_bounds.bottom() <= b_bounds.top() + px(2.)
                        && (a_bounds.left() - b_bounds.left()).abs() <= px(2.)
                        && a_bounds.size.width > px(140.)
                        && b_bounds.size.width > px(140.),
                    "narrow comparison did not stack vertically: A={a_bounds:?}, B={b_bounds:?}, viewport={viewport:?}"
                );
                self.note(
                    "narrow answer area stacks comparison A above B",
                    app,
                    json!({"viewport":{"width":f32::from(viewport.width)},"a":bounds_json(a_bounds),"b":bounds_json(b_bounds)}),
                )?;
                window.resize(size(px(1280.), px(860.)));
                app.sync_assistant_history(cx);
                Self::request_draw(window, cx);
                self.advance();
            }
            8 => {
                let viewport = window.viewport_size();
                if viewport.width < px(1100.) {
                    Self::request_draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    app.assistant.compare.enabled,
                    "comparison layout width check expected comparison mode enabled first"
                );
                app.handle(Action::AssistantCompareToggle, window, cx);
                ensure!(
                    !app.assistant.compare.enabled
                        && !assistant::load_compare_preference(&app.lib).enabled,
                    "turning comparison off did not update state/preference"
                );
                app.sync_assistant_history(cx);
                Self::request_draw(window, cx);
                self.draw_requests = 0;
                self.advance();
            }
            9 => {
                let viewport = window.viewport_size();
                if viewport.width < px(1100.) {
                    Self::request_draw(window, cx);
                    return Ok(false);
                }
                let nav_width = if app.navigation_open { 224. } else { 0. };
                let available = (f32::from(viewport.width) - nav_width - 32.).max(0.);
                let expected_single =
                    assistant::column_width(available, 620., app.assistant.width_mode);
                if (app.assistant_width - expected_single).abs() > 1. {
                    self.draw_requests += 1;
                    ensure!(
                        self.draw_requests < 40,
                        "comparison off did not restore single-model panel width: width={} expected={expected_single}",
                        app.assistant_width
                    );
                    app.sync_assistant_history(cx);
                    Self::request_draw(window, cx);
                    return Ok(false);
                }
                ensure!(
                    !app.assistant_compare_layout_active() && app.assistant_embedded,
                    "comparison off kept widened/overlay layout: width={} embedded={}",
                    app.assistant_width,
                    app.assistant_embedded
                );
                self.note(
                    "turning comparison off restores the original single-model panel width even with comparison history",
                    app,
                    json!({
                        "viewport":{"width":f32::from(viewport.width)},
                        "assistant_width":app.assistant_width,
                        "expected_single_width":expected_single,
                        "embedded":app.assistant_embedded
                    }),
                )?;
                app.handle(Action::AssistantCompareToggle, window, cx);
                ensure!(
                    app.assistant.compare.enabled,
                    "re-enabling comparison did not restore comparison mode"
                );
                app.sync_assistant_history(cx);
                Self::request_draw(window, cx);
                self.draw_requests = 0;
                self.advance();
            }
            10 => {
                let viewport = window.viewport_size();
                let nav_width = if app.navigation_open { 224. } else { 0. };
                let available = (f32::from(viewport.width) - nav_width - 32.).max(0.);
                let expected_single =
                    assistant::column_width(available, 620., app.assistant.width_mode);
                let expected_compare = assistant::comparison_panel_width(expected_single);
                if (app.assistant_width - expected_compare).abs() > 1. {
                    self.draw_requests += 1;
                    ensure!(
                        self.draw_requests < 40,
                        "re-enabling comparison did not widen panel: width={} expected={expected_compare}",
                        app.assistant_width
                    );
                    app.sync_assistant_history(cx);
                    Self::request_draw(window, cx);
                    return Ok(false);
                }
                self.advance();
            }
            11 => {
                let active_before = ai::profiles(&app.lib)?.1;
                ensure!(
                    active_before == self.profile_a,
                    "comparison changed active profile before switch"
                );
                app.handle(
                    Action::AssistantComparisonPrimary(1, ComparisonSide::B),
                    window,
                    cx,
                );
                ensure!(
                    app.chat.history[1]["content"] == "B-first + B-second"
                        && app.chat.history[1]["reasoning_content"] == "B-thinking"
                        && app.chat.history[1]["comparison"]["primary"] == "b"
                        && app.chat.history[1]["comparison"]["a"]["content"]
                            == "A-first + A-second"
                        && app.chat.output == "B-first + B-second",
                    "primary switch did not mirror B into the assistant message: {}",
                    app.chat.history[1]
                );
                ensure!(
                    ai::profiles(&app.lib)?.1 == self.profile_a,
                    "switching primary answer changed the active single model"
                );
                let reopened = Library::open(app.lib.root.clone())?;
                let session =
                    clarora_gpui::chat_store::get(&reopened, assistant::CONTEXT, &app.chat.id)?
                        .context("switched session missing")?;
                ensure!(
                    session.messages[1]["content"] == "B-first + B-second"
                        && session.messages[1]["comparison"]["primary"] == "b",
                    "primary switch was not persisted"
                );
                let cards_before = app.lib.list("ai_cards")?.len();
                app.handle(
                    Action::SaveComparisonAnswer(1, ComparisonSide::A),
                    window,
                    cx,
                );
                app.handle(
                    Action::SaveComparisonAnswer(1, ComparisonSide::B),
                    window,
                    cx,
                );
                let cards = app.lib.list("ai_cards")?;
                let answers = cards
                    .iter()
                    .map(|card| clarora_gpui::data::text(card, "answer"))
                    .collect::<Vec<_>>();
                ensure!(
                    cards.len() == cards_before + 2
                        && answers.contains(&"A-first + A-second".into())
                        && answers.contains(&"B-first + B-second".into())
                        && cards.iter().all(|card| {
                            clarora_gpui::data::text(card, "question") == "对比问题一"
                                && clarora_gpui::data::text(card, "context_text")
                                    .contains("The bread is baked fresh every morning.")
                        }),
                    "per-column save-card actions did not save each column answer: {answers:?}"
                );
                app.sync_assistant_history(cx);
                Self::request_draw(window, cx);
                self.note(
                    "choosing B as the next-turn primary persists content/reasoning, and each column saves its own Q&A card",
                    app,
                    json!({"primary":"b","a_answer":"A-first + A-second","b_answer":"B-first + B-second","cards":cards.len()}),
                )?;
                self.advance();
            }
            12 => {
                self.set_question_and_references(
                    app,
                    window,
                    cx,
                    "对比问题二追问",
                    Some("第二段引用材料"),
                )?;
                self.fixture.enqueue(
                    "a",
                    ResponsePlan::Sse {
                        reasoning: None,
                        pieces: vec!["A2-answer".into()],
                        hold_after: 0,
                        gate: None,
                    },
                );
                self.fixture.enqueue(
                    "b",
                    ResponsePlan::Sse {
                        reasoning: None,
                        pieces: vec!["B2-answer".into()],
                        hold_after: 0,
                        gate: None,
                    },
                );
                ensure!(
                    self.fixture.recorded().len() == 2,
                    "preparing round two auto-sent a request"
                );
                app.handle(Action::Chat, window, cx);
                ensure!(
                    app.chat.running && app.tasks.foreground.is_running(),
                    "round two did not start"
                );
                self.advance();
            }
            13 => {
                let ready = !app.tasks.foreground.is_running()
                    && !app.chat.running
                    && app.assistant.pending.is_none()
                    && app.chat.history.len() == 4;
                if !self.wait_for(|| ready, "round two persisted")? {
                    return Ok(false);
                }
                let recorded = self.fixture.recorded();
                ensure!(recorded.len() == 4, "round two did not send two requests");
                let (a_req, b_req) = if recorded[2].path.starts_with("/a/") {
                    (&recorded[2], &recorded[3])
                } else {
                    (&recorded[3], &recorded[2])
                };
                Self::verify_request(a_req, "a", "model-a", "key-a")?;
                Self::verify_request(b_req, "b", "model-b", "key-b")?;
                ensure!(
                    a_req.body["messages"] == b_req.body["messages"],
                    "round two history differed between the two models"
                );
                let messages = a_req.body["messages"]
                    .as_array()
                    .context("round two messages missing")?;
                ensure!(
                    messages.len() == 4
                        && messages[2]["role"] == "assistant"
                        && messages[2]["content"] == "B-first + B-second"
                        && !messages[2]["content"]
                            .as_str()
                            .is_some_and(|content| content.contains("A-first"))
                        && messages[3]["content"].as_str().is_some_and(|content| {
                            content.contains("对比问题二追问") && content.contains("第二段引用材料")
                        }),
                    "round two did not use the selected primary answer as history: {messages:?}"
                );
                let comparison = assistant::Comparison::from_message(&app.chat.history[3])
                    .context("round two comparison metadata missing")?;
                ensure!(
                    comparison.primary == ComparisonSide::A
                        && comparison.a.content == "A2-answer"
                        && comparison.b.content == "B2-answer"
                        && app.chat.history[1]["comparison"]["primary"] == "b",
                    "round two default primary or prior selection was not preserved"
                );
                self.note(
                    "round two sends identical history and new references to both models, with selected primary B as prior context",
                    app,
                    json!({"history_roles":messages.iter().map(|m|m["role"].clone()).collect::<Vec<_>>(),"prior_primary":"b","turn2_primary":"a"}),
                )?;
                self.advance();
            }
            14 => {
                self.set_question_and_references(
                    app,
                    window,
                    cx,
                    "单栏失败问题",
                    Some("失败轮引用"),
                )?;
                self.fixture.enqueue(
                    "a",
                    ResponsePlan::Error {
                        status: 500,
                        message: "A-side-failure-detail".into(),
                    },
                );
                self.fixture.enqueue(
                    "b",
                    ResponsePlan::Sse {
                        reasoning: None,
                        pieces: vec!["B-only-success".into()],
                        hold_after: 0,
                        gate: None,
                    },
                );
                app.handle(Action::Chat, window, cx);
                ensure!(
                    app.chat.running && app.tasks.foreground.is_running(),
                    "one-side failure round did not start"
                );
                self.advance();
            }
            15 => {
                let ready = !app.tasks.foreground.is_running()
                    && !app.chat.running
                    && app.assistant.pending.is_none()
                    && app.chat.history.len() == 6;
                if !self.wait_for(|| ready, "one-side failure round persisted")? {
                    return Ok(false);
                }
                let comparison = assistant::Comparison::from_message(&app.chat.history[5])
                    .context("failed-side comparison metadata missing")?;
                ensure!(
                    app.chat.history[5]["content"] == "B-only-success"
                        && app.chat.history[5]["reasoning_content"] == ""
                        && comparison.primary == ComparisonSide::B
                        && comparison.b.content == "B-only-success"
                        && comparison.a.content.is_empty()
                        && comparison.a.error.contains("A-side-failure-detail")
                        && app.assistant.error.is_empty(),
                    "one-side failure did not save with fallback primary B and retained error: {comparison:?}"
                );
                let before = app.chat.history.clone();
                let cards_before = app.lib.list("ai_cards")?.len();
                app.handle(
                    Action::AssistantComparisonPrimary(5, ComparisonSide::A),
                    window,
                    cx,
                );
                ensure!(
                    app.chat.history == before,
                    "failed column was accepted as primary answer"
                );
                app.handle(
                    Action::SaveComparisonAnswer(5, ComparisonSide::A),
                    window,
                    cx,
                );
                ensure!(
                    app.lib.list("ai_cards")?.len() == cards_before,
                    "failed column was saved as a Q&A card"
                );
                app.handle(
                    Action::SaveComparisonAnswer(5, ComparisonSide::B),
                    window,
                    cx,
                );
                let cards = app.lib.list("ai_cards")?;
                ensure!(
                    cards.len() == cards_before + 1
                        && cards.iter().any(
                            |card| clarora_gpui::data::text(card, "answer") == "B-only-success"
                        ),
                    "successful column in a partial failure could not be saved"
                );
                self.note(
                    "one failed column is retained with its error while the successful column is saved and usable, defaulting primary to B",
                    app,
                    json!({"primary":"b","a_error":comparison.a.error,"b_content":comparison.b.content}),
                )?;
                self.advance();
            }
            16 => {
                self.set_question_and_references(
                    app,
                    window,
                    cx,
                    "双栏失败问题",
                    Some("双失败引用"),
                )?;
                self.fixture.enqueue(
                    "a",
                    ResponsePlan::Error {
                        status: 502,
                        message: "A-both-fail-reason".into(),
                    },
                );
                self.fixture.enqueue(
                    "b",
                    ResponsePlan::Error {
                        status: 503,
                        message: "B-both-fail-reason".into(),
                    },
                );
                app.handle(Action::Chat, window, cx);
                ensure!(
                    app.chat.running && app.tasks.foreground.is_running(),
                    "both-fail round did not start"
                );
                self.advance();
            }
            17 => {
                let ready = !app.tasks.foreground.is_running()
                    && !app.chat.running
                    && app.assistant.pending.is_some()
                    && !app.assistant.error.is_empty();
                if !self.wait_for(|| ready, "both-fail completion")? {
                    return Ok(false);
                }
                let pending = app.assistant.pending.as_ref().context("pending missing")?;
                let failed = app
                    .assistant
                    .failed_comparison
                    .as_ref()
                    .context("failed comparison state missing")?;
                ensure!(
                    app.chat.history.len() == 6
                        && pending.0 == "双栏失败问题"
                        && pending.1.len() == 1
                        && pending.1[0].text == "双失败引用"
                        && app.value(crate::InputKey::Question, cx) == "双栏失败问题"
                        && app.assistant.references.len() == 1
                        && app.assistant.references[0].text == "双失败引用"
                        && failed.a.finished
                        && failed.b.finished
                        && failed.a.error.contains("A-both-fail-reason")
                        && failed.b.error.contains("B-both-fail-reason"),
                    "both-fail state lost question/reference or merged side errors: pending={pending:?}, failed={failed:?}, error={:?}",
                    app.assistant.error
                );
                let reopened = Library::open(app.lib.root.clone())?;
                let session =
                    clarora_gpui::chat_store::get(&reopened, assistant::CONTEXT, &app.chat.id)?
                        .context("session missing after both-fail")?;
                ensure!(
                    session.messages.len() == 6 && session.messages == app.chat.history,
                    "both-fail round wrote or changed persisted history"
                );
                self.note(
                    "both columns failing keeps the question and references, shows separate errors, and writes no history",
                    app,
                    json!({"a_error":failed.a.error,"b_error":failed.b.error,"history":app.chat.history.len()}),
                )?;
                app.sync_assistant_history(cx);
                Self::request_draw(window, cx);
                self.draw_requests = 0;
                self.advance();
            }
            18 => {
                if app
                    .assistant
                    .history_view
                    .as_ref()
                    .and_then(|view| view.read(cx).comparison_column_bounds(4))
                    .is_none()
                {
                    self.draw_requests += 1;
                    ensure!(
                        self.draw_requests < 40,
                        "failed pending comparison columns never painted"
                    );
                    app.sync_assistant_history(cx);
                    Self::request_draw(window, cx);
                    return Ok(false);
                }
                self.set_question_and_references(
                    app,
                    window,
                    cx,
                    "取消轮问题",
                    Some("取消轮引用"),
                )?;
                let gate_a = Gate::new();
                let gate_b = Gate::new();
                self.fixture.enqueue(
                    "a",
                    ResponsePlan::Sse {
                        reasoning: None,
                        pieces: vec!["取消A首段".into(), "取消A尾段".into()],
                        hold_after: 1,
                        gate: Some(gate_a.clone()),
                    },
                );
                self.fixture.enqueue(
                    "b",
                    ResponsePlan::Sse {
                        reasoning: None,
                        pieces: vec!["取消B首段".into(), "取消B尾段".into()],
                        hold_after: 1,
                        gate: Some(gate_b.clone()),
                    },
                );
                self.gate_cancel_a = Some(gate_a);
                self.gate_cancel_b = Some(gate_b);
                app.handle(Action::Chat, window, cx);
                ensure!(
                    app.chat.running && app.tasks.foreground.is_running(),
                    "cancel round did not start"
                );
                self.advance();
            }
            19 => {
                let ready = app.chat.comparison.as_ref().is_some_and(|comparison| {
                    comparison.a.content == "取消A首段" && comparison.b.content == "取消B首段"
                });
                if !self.wait_for(|| ready, "cancel round first chunks")? {
                    return Ok(false);
                }
                app.handle(Action::Cancel, window, cx);
                if let Some(gate) = &self.gate_cancel_a {
                    gate.open();
                }
                if let Some(gate) = &self.gate_cancel_b {
                    gate.open();
                }
                self.advance();
            }
            20 => {
                let ready = !app.tasks.foreground.is_running()
                    && !app.chat.running
                    && app.assistant.pending.is_some()
                    && !app.assistant.error.is_empty();
                if !self.wait_for(|| ready, "cancel completion")? {
                    return Ok(false);
                }
                let pending = app.assistant.pending.as_ref().context("pending missing")?;
                let failed = app
                    .assistant
                    .failed_comparison
                    .as_ref()
                    .context("cancelled comparison state missing")?;
                ensure!(
                    app.chat.history.len() == 6
                        && pending.0 == "取消轮问题"
                        && pending.1.len() == 1
                        && pending.1[0].text == "取消轮引用"
                        && app.value(crate::InputKey::Question, cx) == "取消轮问题"
                        && app.assistant.references.len() == 1
                        && failed.a.finished
                        && failed.b.finished
                        && failed.a.error == "已取消"
                        && failed.b.error == "已取消"
                        && failed.a.content == "取消A首段"
                        && failed.b.content == "取消B首段",
                    "cancel did not stop both columns or keep question/references: pending={pending:?}, failed={failed:?}, error={:?}",
                    app.assistant.error
                );
                self.note(
                    "cancel stops both streaming columns together, preserves partial text, and keeps question/references without saving",
                    app,
                    json!({
                        "a_error":failed.a.error,"b_error":failed.b.error,
                        "a_content":failed.a.content,"b_content":failed.b.content,
                        "history":app.chat.history.len()
                    }),
                )?;
                self.advance();
            }
            21 => {
                let reopened = Library::open(app.lib.root.clone())?;
                let mut state = clarora_gpui::chat_store::State::default();
                ensure!(
                    state.switch_context(&reopened, assistant::CONTEXT)?,
                    "fresh chat state did not load comparison session"
                );
                ensure!(
                    state.history == app.chat.history
                        && state.history.len() == 6
                        && state.output == "B-only-success"
                        && state.reasoning.is_empty()
                        && state.comparison.is_none(),
                    "fresh chat state did not restore primary output/history: output={:?}, history={}, comparison={:?}",
                    state.output,
                    state.history.len(),
                    state.comparison
                );
                let loaded_comparison = assistant::Comparison::from_message(&state.history[1])
                    .context("reopened comparison metadata missing")?;
                ensure!(
                    loaded_comparison.primary == ComparisonSide::B
                        && loaded_comparison.a.content == "A-first + A-second"
                        && loaded_comparison.b.content == "B-first + B-second",
                    "reopened comparison metadata changed: {loaded_comparison:?}"
                );
                let preference = assistant::load_compare_preference(&reopened);
                ensure!(
                    preference.enabled
                        && preference.a == format!("api:{}", self.profile_a)
                        && preference.b == format!("api:{}", self.profile_b),
                    "reopened comparison preference changed: {preference:?}"
                );
                let messages = assistant::messages_for(
                    "重开后新问题",
                    &[],
                    &state.history,
                    clarora_gpui::language::TargetLang::Zh,
                )?;
                let assistant_contents = messages
                    .iter()
                    .filter(|message| message["role"] == "assistant")
                    .filter_map(|message| message["content"].as_str())
                    .collect::<Vec<_>>();
                ensure!(
                    assistant_contents == vec!["B-first + B-second", "A2-answer", "B-only-success"],
                    "reopened outbound context did not use each stored primary: {assistant_contents:?}"
                );
                let errors = self.fixture.take_errors();
                ensure!(
                    errors.is_empty(),
                    "fixture reported unexpected request errors: {errors:?}"
                );
                self.note(
                    "reopening the library restores comparison history, selected primary answers, and comparison preference",
                    app,
                    json!({
                        "history":state.history.len(),
                        "output":state.output,
                        "assistant_contents":assistant_contents,
                        "preference":preference
                    }),
                )?;
                self.report(Some(true), None)?;
                return Ok(true);
            }
            _ => {
                self.report(Some(true), None)?;
                return Ok(true);
            }
        }
        Ok(false)
    }
}

fn bounds_json(bounds: Bounds<Pixels>) -> Value {
    json!({
        "left": f32::from(bounds.left()),
        "top": f32::from(bounds.top()),
        "right": f32::from(bounds.right()),
        "bottom": f32::from(bounds.bottom()),
        "width": f32::from(bounds.size.width),
        "height": f32::from(bounds.size.height),
    })
}

impl diagnostics::Probe for Probe {
    fn tick(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        self.check(app, window, cx)
    }
    fn failed(&mut self, error: String) -> Result<()> {
        self.report(Some(false), Some(error))
    }
    fn cleanup(&mut self, app: &mut AppView, _window: &mut Window, cx: &mut Context<AppView>) {
        app.tasks.foreground.cancel();
        if let Some(gate) = self.gate_round1_a.take() {
            gate.open();
        }
        if let Some(gate) = self.gate_round1_b.take() {
            gate.open();
        }
        if let Some(gate) = self.gate_cancel_a.take() {
            gate.open();
        }
        if let Some(gate) = self.gate_cancel_b.take() {
            gate.open();
        }
        if let Some(previous) = self.clipboard.take() {
            cx.write_to_clipboard(
                previous.unwrap_or_else(|| ClipboardItem::new_string(String::new())),
            );
        }
    }
}
