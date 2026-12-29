//! Hidden-window E2E for sense-group dialog, generation task, practice list,
//! native libmpv ranges, policies, keyboard/audio switching and deletion.
use crate::audio_sense_groups_controller::PracticePhase;
use crate::*;
use clarora_gpui::audio_sense_groups::{self as sense, Policy, Source};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::Arc,
    thread,
};

const GROUP: &str = "probe-sense-group";
const AUDIO_A: &str = "probe-sense-audio-a";
const AUDIO_B: &str = "probe-sense-audio-b";

fn task_state_name(state: TaskState) -> &'static str {
    match state {
        TaskState::Running => "running",
        TaskState::Cancelling => "cancelling",
        TaskState::Succeeded => "succeeded",
        TaskState::Failed => "failed",
        TaskState::Cancelled => "cancelled",
    }
}

fn serve_http(mut stream: TcpStream) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut bytes = Vec::new();
    let mut buf = [0u8; 8192];
    let split = loop {
        let read = stream.read(&mut buf)?;
        ensure!(read > 0, "probe server request headers interrupted");
        bytes.extend_from_slice(&buf[..read]);
        if let Some(index) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break index + 4;
        }
    };
    let headers = String::from_utf8_lossy(&bytes[..split]).to_string();
    let length = headers
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())
                .flatten()
        })
        .context("probe server missing content-length")?;
    while bytes.len() < split + length {
        let read = stream.read(&mut buf)?;
        ensure!(read > 0, "probe server request body interrupted");
        bytes.extend_from_slice(&buf[..read]);
    }
    let body: Value = serde_json::from_slice(&bytes[split..split + length])?;
    let path = headers
        .lines()
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .nth(1)
        .unwrap_or("")
        .to_string();
    let (status, response) = probe_response(&path, &body);
    let body = response.to_string();
    let header = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        if status == 200 { "OK" } else { "ERR" },
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    Ok(())
}

fn probe_response(path: &str, body: &Value) -> (u16, Value) {
    if path == "/responses" {
        let content = body["input"][0]["content"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let has_audio = content
            .iter()
            .any(|part| part["type"].as_str() == Some("input_audio"));
        let user_text = content
            .iter()
            .find_map(|part| part["text"].as_str())
            .unwrap_or("{}");
        let user: Value = serde_json::from_str(user_text).unwrap_or(Value::Null);
        let chunk_id = user["chunk_id"].as_u64().unwrap_or(0);
        let payload = if has_audio {
            let window_duration = user["window_duration_ms"].as_u64().unwrap_or(16_000);
            let split = (window_duration / 2).clamp(1_000, 15_000);
            let mut units = vec![json!({
                "start_ms": 0,
                "end_ms": split,
                "text": "Hello there.",
                "break_after": "strong"
            })];
            if window_duration > split {
                units.push(json!({
                    "start_ms": split,
                    "end_ms": window_duration,
                    "text": "Goodbye now.",
                    "break_after": "none"
                }));
            }
            json!({"schema_version":1,"chunk_id":chunk_id,"units":units})
        } else {
            let cues = user["cues"].as_array().cloned().unwrap_or_default();
            let core_start = user["core_start_ms"].as_u64().unwrap_or(0);
            let core_end = user["core_end_ms"].as_u64().unwrap_or(16_000);
            let cue = cues.iter().find(|cue| {
                let end = cue["end_ms"].as_u64().unwrap_or(0);
                end >= core_start && end < core_end
            });
            let breaks: Vec<Value> = cue
                .into_iter()
                .map(|cue| {
                    json!({"after_cue_id": cue["id"].as_u64().unwrap_or(0), "strength": "strong"})
                })
                .collect();
            json!({"schema_version":2,"chunk_id":chunk_id,"breaks":breaks})
        };
        let text = serde_json::to_string(&payload).unwrap_or_default();
        return (
            200,
            json!({
                "object":"response",
                "status":"completed",
                "output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}]
            }),
        );
    }
    if path == "/chat/completions" {
        let user_text = body["messages"][1]["content"].as_str().unwrap_or("{}");
        let user: Value = serde_json::from_str(user_text).unwrap_or(Value::Null);
        let chunk_id = user["chunk_id"].as_u64().unwrap_or(0);
        let cues = user["cues"].as_array().cloned().unwrap_or_default();
        let core_start = user["core_start_ms"].as_u64().unwrap_or(0);
        let core_end = user["core_end_ms"].as_u64().unwrap_or(16_000);
        let cue = cues.iter().find(|cue| {
            let end = cue["end_ms"].as_u64().unwrap_or(0);
            end >= core_start && end < core_end
        });
        let payload = json!({
            "schema_version":2,
            "chunk_id":chunk_id,
            "breaks": cue.into_iter().map(|cue| json!({
                "after_cue_id": cue["id"].as_u64().unwrap_or(0),
                "strength": "strong"
            })).collect::<Vec<_>>()
        });
        return (
            200,
            json!({"choices":[{"message":{"content":payload.to_string()},"finish_reason":"stop"}]}),
        );
    }
    (500, json!({"error":{"message":"unexpected probe request"}}))
}

fn start_fixture_server() -> Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}", listener.local_addr()?);
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = serve_http(stream);
        }
    });
    Ok(url)
}

pub(crate) fn prepare(out: &Path) -> Result<Library> {
    clarora_gpui::audio_sense_groups_ai::clear_capability_cache();
    let lib = Library::open(out.join("library"))?;
    let media = lib.root.join("media");
    fs::create_dir_all(&media)?;
    let wav_path = media.join("sense-groups.wav");
    {
        let mut writer = hound::WavWriter::create(
            &wav_path,
            hound::WavSpec {
                channels: 1,
                sample_rate: 16_000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        for i in 0..256_000usize {
            writer.write_sample((((i as f64) * 0.07).sin() * 8_000.) as i16)?;
        }
        writer.finalize()?;
    }
    let srt_path = media.join("sense-groups.srt");
    fs::write(
        &srt_path,
        "1\n00:00:00,000 --> 00:00:08,000\nHello there.\n\n2\n00:00:08,000 --> 00:00:16,000\nGoodbye now.\n",
    )?;
    lib.put(
        "listening_practices",
        json!({"id": GROUP, "name": "按意群精听探针"}),
    )?;
    for (id, name) in [(AUDIO_A, "按意群探针 A"), (AUDIO_B, "按意群探针 B")] {
        lib.put(
            "listening_audios",
            json!({
                "id": id,
                "practice_id": GROUP,
                "name": name,
                "audio_uri": wav_path.to_string_lossy(),
                "subtitle_uri": srt_path.to_string_lossy(),
                "created_at": now(),
            }),
        )?;
    }
    lib.set_setting("library_group", GROUP)?;
    lib.set_setting("last_page", "listening")?;
    let config = ai::Config {
        provider: ai::PROVIDER_CUSTOM.into(),
        base_url: "https://api.openai.com/v1".into(),
        model: "gpt-6.3-astra".into(),
        ..Default::default()
    };
    ai::save(&lib, config, "fixture-key", "")?;
    let url = start_fixture_server()?;
    clarora_gpui::audio_sense_groups_ai::diagnostic::configure(&lib, &url)?;
    Ok(lib)
}

pub(crate) struct Probe {
    out: PathBuf,
    started: Instant,
    stage: usize,
    cases: Vec<Value>,
    observations: Vec<Value>,
    saved_revision: Option<String>,
    last_request_id: u64,
    pause_position: f64,
    advance_seen_next: bool,
    settle: u8,
    _server_guard: Arc<()>,
}

impl Probe {
    pub fn new(out: &Path) -> Self {
        Self {
            out: out.into(),
            started: Instant::now(),
            stage: 0,
            cases: vec![],
            observations: vec![],
            saved_revision: None,
            last_request_id: 0,
            pause_position: 0.,
            advance_seen_next: false,
            settle: 0,
            _server_guard: Arc::new(()),
        }
    }
    fn note(&mut self, name: &str, app: &AppView) {
        self.cases.push(json!({
            "case": name,
            "passed": true,
            "observation": Self::observation(app, name),
        }));
    }
    fn observation(app: &AppView, event: &str) -> Value {
        let snapshot = app.media.snapshot.clone();
        json!({
            "event": event,
            "current_id": app.audio.current_id,
            "position": snapshot.position,
            "duration": snapshot.duration,
            "paused": snapshot.paused,
            "eof": snapshot.eof,
            "range_request_id": snapshot.range_request_id,
            "load_revision": snapshot.load_revision,
            "path": snapshot.path,
            "session_mode": format!("{:?}", app.media.session.mode),
            "repeat_mode": format!("{:?}", app.audio.repeat_mode),
            "loop_a": app.media.session.loop_a,
            "loop_b": app.media.session.loop_b,
            "sense_active": app.sense_active(),
            "blind": app.audio.blind.enabled,
            "practice": app.audio.sense.practice.as_ref().map(|practice| json!({
                "segment_index": practice.segment_index,
                "policy": practice.policy,
                "phase": format!("{:?}", practice.phase),
                "loaded": practice.loaded,
                "expected_request_id": practice.expected_request_id,
                "position_ms": practice.position_ms,
                "revision": practice.revision,
                "has_lease": practice.lease.is_some(),
                "pending_play": practice.pending_play,
            })),
            "task_notice": app.tasks.audio_sense_groups.notice.as_ref().map(|notice| json!({
                "state": task_state_name(notice.state),
                "detail": notice.detail,
            })),
        })
    }
    fn record(&mut self, app: &AppView, event: &str) {
        if self.observations.len() < 240 {
            self.observations.push(Self::observation(app, event));
        }
    }
    fn settle_render(&mut self, window: &mut Window, cx: &mut Context<AppView>) -> bool {
        if self.settle < 4 {
            self.settle += 1;
            Self::draw(window, cx);
            return false;
        }
        self.settle = 0;
        true
    }
    fn key(key: &str, window: &mut Window, cx: &mut Context<AppView>) {
        let stroke =
            Keystroke::parse_with_os(key, cx.platform_info().os).expect("diagnostic keystroke");
        let handle = window.window_handle();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                window.draw(cx).clear(cx);
                window.dispatch_keystroke(stroke, cx);
            });
        });
    }
    fn draw(window: &Window, cx: &mut Context<AppView>) {
        let handle = window.window_handle();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| window.draw(cx).clear(cx));
        });
    }
    fn loaded(app: &AppView) -> bool {
        let snap = app.media.snapshot.clone();
        app.audio.sense.practice.as_ref().is_some_and(|practice| {
            practice.loaded
                && snap.range_request_id == practice.expected_request_id
                && !snap.path.is_empty()
                && practice.lease == app.media.session.lease()
                && app.media.session.is_audio(&practice.audio_id)
        })
    }
    fn active_phase(&self, app: &AppView) -> Option<PracticePhase> {
        app.audio
            .sense
            .practice
            .as_ref()
            .map(|practice| practice.phase)
    }
    fn segment(&self, app: &AppView) -> Option<usize> {
        app.audio
            .sense
            .practice
            .as_ref()
            .map(|practice| practice.segment_index)
    }
    fn report(&self, passed: bool, error: Option<String>) -> Result<()> {
        fs::write(
            self.out.join("audio-sense-groups-report.json"),
            serde_json::to_vec_pretty(&json!({
                "passed": passed,
                "stage": self.stage,
                "error": error,
                "cases": self.cases,
                "observations": self.observations,
                "real_libmpv": true,
                "hidden_native_window": true,
                "native_key_events": true,
                "native_pointer_events": false,
                "physical_input_verified": false,
            }))?,
        )?;
        Ok(())
    }
    fn step(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        ensure!(
            self.started.elapsed() < Duration::from_secs(80),
            "audio sense-groups probe timeout stage {}: {}",
            self.stage,
            app.status
        );
        app.poll_data(window, cx);
        app.media.poll();
        let snap = app.media.snapshot.clone();
        match self.stage {
            0 => {
                app.media.player = Player::without_audio_device();
                app.media.preloader = Player::without_audio_device();
                app.handle(Action::Page("listening".into()), window, cx);
                self.stage += 1;
            }
            1 => {
                if app.page != "listening"
                    || app.audio.practice_id != GROUP
                    || !app
                        .audio
                        .audios
                        .iter()
                        .any(|row| text(row, "id") == AUDIO_A)
                {
                    return Ok(false);
                }
                app.handle(Action::Audio(AUDIO_A.into()), window, cx);
                app.media.player.set("pause", "yes");
                app.media.player.command(["seek", "0", "absolute+exact"]);
                self.stage += 1;
            }
            2 => {
                if app.audio.current_id != AUDIO_A
                    || app.audio.cues.len() != 2
                    || (snap.duration - 16.).abs() > 0.4
                    || snap.path.is_empty()
                {
                    return Ok(false);
                }
                if !snap.paused || snap.position > 0.15 {
                    app.media.player.set("pause", "yes");
                    app.media.player.command(["seek", "0", "absolute+exact"]);
                    return Ok(false);
                }
                ensure!(
                    !app.sense_active() && app.audio.sense.saved.is_none(),
                    "fixture unexpectedly had sense groups"
                );
                app.audio.repeat_mode = PlaybackMode::Ab;
                app.media.session.mode = PlaybackMode::Ab;
                app.media.session.loop_a = Some(1.0);
                app.media.session.loop_b = Some(3.0);
                app.media.player.set("speed", "2.0");
                self.note("audio fixture ready with pre-existing A/B preference", app);
                app.handle(Action::AudioSenseGroupsOpen, window, cx);
                ensure!(
                    window.has_active_dialog(cx),
                    "opening saved-less entry did not show confirmation dialog"
                );
                ensure!(
                    !app.sense_active()
                        && app.audio.sense.saved.is_none()
                        && sense::load_job(&app.lib, AUDIO_A)?.is_none(),
                    "confirmation dialog created a job or result before confirming"
                );
                self.stage += 1;
            }
            3 => {
                if !window.has_active_dialog(cx) {
                    return Ok(false);
                }
                if !self.settle_render(window, cx) {
                    return Ok(false);
                }
                ensure!(!app.audio.blind.enabled, "fixture started blind");
                self.note(
                    "entry opens confirmation dialog without creating a job or playing",
                    app,
                );
                Self::key("escape", window, cx);
                self.stage += 1;
            }
            4 => {
                if window.has_active_dialog(cx) {
                    return Ok(false);
                }
                ensure!(
                    !app.sense_active()
                        && app.audio.sense.saved.is_none()
                        && sense::load_job(&app.lib, AUDIO_A)?.is_none(),
                    "cancelling confirmation dialog changed playback or job state"
                );
                self.note("cancelling dialog keeps ordinary playback and no job", app);
                app.open_audio_sense_groups_dialog(Some(Source::TimedCues), false, window, cx)?;
                ensure!(
                    window.has_active_dialog(cx),
                    "alternate subtitle-mode confirmation did not open"
                );
                self.stage += 1;
            }
            5 => {
                if !window.has_active_dialog(cx) {
                    return Ok(false);
                }
                if !self.settle_render(window, cx) {
                    return Ok(false);
                }
                self.note(
                    "alternate mode option opens confirmation in same dialog",
                    app,
                );
                Self::key("escape", window, cx);
                self.stage += 1;
            }
            6 => {
                if window.has_active_dialog(cx) {
                    return Ok(false);
                }
                ensure!(
                    app.audio.sense.saved.is_none()
                        && sense::load_job(&app.lib, AUDIO_A)?.is_none(),
                    "dialog cancel left side effects before generate"
                );
                app.handle(
                    Action::AudioSenseGroupsGenerate(Source::TimedCues),
                    window,
                    cx,
                );
                ensure!(
                    app.tasks.audio_sense_groups.lane.is_running(),
                    "subtitle generation did not start"
                );
                self.stage += 1;
            }
            7 => {
                if app.tasks.audio_sense_groups.lane.is_running() {
                    return Ok(false);
                }
                let notice = app
                    .tasks
                    .audio_sense_groups
                    .notice
                    .as_ref()
                    .context("missing failed task notice")?;
                ensure!(
                    notice.state == TaskState::Failed
                        && notice.detail.contains("字幕方案版本或块编号不匹配"),
                    "failure notice lost its concrete reason: {}",
                    notice.detail
                );
                ensure!(
                    app.status.contains("字幕方案版本或块编号不匹配"),
                    "status lost the failure reason: {}",
                    app.status
                );
                ensure!(
                    sense::load_job(&app.lib, AUDIO_A)?.is_none()
                        && app.audio.sense.saved.is_none(),
                    "invalid proposal left a job or saved set"
                );
                self.note(
                    "invalid proposal failure preserves reason in task notice and status",
                    app,
                );
                app.handle(
                    Action::AudioSenseGroupsGenerate(Source::NativeAudio),
                    window,
                    cx,
                );
                ensure!(
                    app.tasks.audio_sense_groups.notice.is_some()
                        && app.tasks.audio_sense_groups.target.is_some()
                        && sense::load_job(&app.lib, AUDIO_A)?.is_some(),
                    "confirm action did not create a background sense task"
                );
                self.note("confirm action starts background generation task", app);
                self.stage += 1;
            }
            8 => {
                if let Some(saved) = app.audio.sense.saved.clone() {
                    let notice_state =
                        app.tasks.audio_sense_groups.notice.as_ref().map(|notice| {
                            (notice.state, notice.detail.clone(), notice.model.clone())
                        });
                    let Some((state, detail, model)) = notice_state else {
                        return Ok(false);
                    };
                    if state == TaskState::Running || state == TaskState::Cancelling {
                        return Ok(false);
                    }
                    ensure!(
                        state == TaskState::Succeeded,
                        "generation notice not succeeded: {} {detail}",
                        task_state_name(state)
                    );
                    ensure!(
                        saved.source == Source::NativeAudio
                            && saved.payload.segments.len() == 2
                            && saved.payload.segments.iter().all(|segment| {
                                segment.end_ms - segment.start_ms >= 5_000
                                    && segment.end_ms - segment.start_ms <= 15_000
                            }),
                        "saved native sense groups invalid: {saved:?}"
                    );
                    ensure!(
                        saved.payload.segments[0].start_ms == 0
                            && saved.payload.segments[0].end_ms == 8_000
                            && saved.payload.segments[1].start_ms == 8_000
                            && saved.payload.segments[1].end_ms == 16_000
                            && saved.media_sha256.len() == 64
                            && saved.original_cue_sha256.is_none(),
                        "saved segment bindings wrong"
                    );
                    ensure!(
                        detail.contains("2")
                            && model
                                .as_deref()
                                .is_some_and(|m| m.contains("gpt-6.3-astra")),
                        "success notice lacks count or model: {detail} {model:?}"
                    );
                    ensure!(
                        sense::load_job(&app.lib, AUDIO_A)?.is_none(),
                        "completed job marker not removed"
                    );
                    let progress = sense::load_progress(&app.lib, AUDIO_A, &saved.revision)?
                        .context("committed set has no initial progress")?;
                    ensure!(
                        progress.segment_index == 0
                            && progress.position_ms == 0
                            && progress.policy == Policy::Stop,
                        "initial progress wrong: {progress:?}"
                    );
                    ensure!(
                        !app.sense_active(),
                        "generation completion entered practice automatically"
                    );
                    ensure!(
                        app.audio.current_id == AUDIO_A && snap.paused && snap.position <= 0.2,
                        "generation completion autoplayed or seeked"
                    );
                    self.saved_revision = Some(saved.revision.clone());
                    self.note(
                        "native HTTP generation commits two anchored segments, notification and no autoplay",
                        app,
                    );
                    app.handle(Action::AudioSenseGroupsOpen, window, cx);
                    ensure!(
                        app.sense_active(),
                        "saved result did not enter practice directly"
                    );
                    ensure!(
                        app.audio.repeat_mode == PlaybackMode::Normal
                            && app.media.session.mode == PlaybackMode::Normal
                            && app.media.session.loop_a.is_none()
                            && app.media.session.loop_b.is_none(),
                        "entering practice did not temporarily suspend A/B repetition"
                    );
                    self.last_request_id = app
                        .audio
                        .sense
                        .practice
                        .as_ref()
                        .map(|practice| practice.expected_request_id)
                        .unwrap_or(0);
                    self.note("entering practice saves and suspends A/B preference", app);
                    self.stage += 1;
                    return Ok(false);
                }
                let failed = app
                    .tasks
                    .audio_sense_groups
                    .notice
                    .as_ref()
                    .is_some_and(|notice| {
                        matches!(notice.state, TaskState::Failed | TaskState::Cancelled)
                    });
                if failed {
                    let notice = app.tasks.audio_sense_groups.notice.as_ref();
                    anyhow::bail!(
                        "generation failed: {:?}",
                        notice.map(|notice| notice.detail.clone())
                    );
                }
                if !app.tasks.audio_sense_groups.lane.is_running()
                    && app.audio.sense.saved.is_none()
                {
                    // A completed event may still be waiting for the next poll.
                    return Ok(false);
                }
            }
            9 => {
                if !Self::loaded(app) || self.active_phase(app) != Some(PracticePhase::Paused) {
                    return Ok(false);
                }
                let practice = app.audio.sense.practice.as_ref().context("practice")?;
                ensure!(
                    practice.segment_index == 0
                        && practice.expected_request_id == self.last_request_id
                        && snap.paused
                        && snap.position < 0.3
                        && snap.duration >= 15.5
                        && snap.duration <= 16.5,
                    "entered practice did not load paused at first segment"
                );
                self.record(app, "entered paused range 0-8s");
                self.note("practice opens loaded paused at first saved segment", app);
                Self::draw(window, cx);
                app.handle(Action::Play, window, cx);
                self.stage += 1;
            }
            10 => {
                if !snap.paused
                    && self.active_phase(app) == Some(PracticePhase::Playing)
                    && snap.position > 0.15
                {
                    ensure!(
                        snap.range_request_id == self.last_request_id,
                        "play toggled caused an unexpected reload"
                    );
                    self.record(app, "playing segment 0");
                    self.note("Play starts the loaded range without reloading", app);
                    self.pause_position = snap.position;
                    app.handle(Action::Play, window, cx);
                    self.stage += 1;
                }
            }
            11 => {
                if snap.paused && self.active_phase(app) == Some(PracticePhase::Paused) {
                    ensure!(
                        snap.range_request_id == self.last_request_id
                            && snap.position >= self.pause_position - 0.15,
                        "pause changed range identity or rewound"
                    );
                    self.record(app, "paused within segment 0");
                    self.note("Play pauses within the current segment", app);
                    app.handle(Action::Play, window, cx);
                    self.stage += 1;
                }
            }
            12 => {
                if !snap.paused
                    && self.active_phase(app) == Some(PracticePhase::Playing)
                    && snap.position > self.pause_position + 0.1
                {
                    ensure!(
                        snap.range_request_id == self.last_request_id,
                        "resume reloaded the range"
                    );
                    self.record(app, "resumed segment 0");
                    self.note("Play resumes without reloading or rewinding", app);
                    self.stage += 1;
                }
            }
            13 => {
                if self.active_phase(app) == Some(PracticePhase::Ended) && snap.eof && snap.paused {
                    let practice = app.audio.sense.practice.as_ref().context("practice")?;
                    ensure!(
                        practice.segment_index == 0
                            && practice.position_ms == 0
                            && practice.expected_request_id == self.last_request_id
                            && snap.range_request_id == self.last_request_id
                            && snap.position >= 7.4
                            && snap.position <= 8.15
                            && app.audio.current_id == AUDIO_A,
                        "Stop end did not pause at native range end with start checkpoint"
                    );
                    let progress = sense::load_progress(
                        &app.lib,
                        AUDIO_A,
                        self.saved_revision.as_deref().context("revision")?,
                    )?
                    .context("progress")?;
                    ensure!(
                        progress.segment_index == 0
                            && progress.position_ms == 0
                            && progress.policy == Policy::Stop,
                        "ended Stop checkpoint not persisted at segment start"
                    );
                    self.record(app, "policy stop ended segment 0");
                    self.note(
                        "native end with Stop pauses at segment end and checkpoints segment start",
                        app,
                    );
                    app.handle(Action::Play, window, cx);
                    self.stage += 1;
                }
            }
            14 => {
                if Self::loaded(app) && self.active_phase(app) == Some(PracticePhase::Playing) {
                    let practice = app.audio.sense.practice.as_ref().context("practice")?;
                    if practice.expected_request_id > self.last_request_id
                        && snap.range_request_id == practice.expected_request_id
                        && snap.position < 0.5
                    {
                        ensure!(
                            practice.segment_index == 0,
                            "replay after Stop changed segment"
                        );
                        let previous = self.last_request_id;
                        self.last_request_id = practice.expected_request_id;
                        self.record(app, "replayed segment 0 after Stop");
                        self.note("Play after Stop reloads from the saved segment start", app);
                        ensure!(
                            previous < self.last_request_id,
                            "request id did not advance"
                        );
                        app.handle(Action::AudioSenseGroupsStep(1), window, cx);
                        self.stage += 1;
                    }
                }
            }
            15 => {
                if Self::loaded(app)
                    && self.active_phase(app) == Some(PracticePhase::Playing)
                    && self.segment(app) == Some(1)
                {
                    let practice = app.audio.sense.practice.as_ref().context("practice")?;
                    if snap.range_request_id == practice.expected_request_id
                        && snap.position >= 8.0
                        && snap.position < 8.6
                    {
                        ensure!(
                            practice.expected_request_id > self.last_request_id,
                            "next segment did not reload a new range"
                        );
                        self.last_request_id = practice.expected_request_id;
                        self.record(app, "stepped to segment 1 while playing");
                        self.note(
                            "next segment loads its own range and keeps playing intent",
                            app,
                        );
                        app.handle(Action::AudioSenseGroupsStep(1), window, cx);
                        ensure!(
                            self.segment(app) == Some(1)
                                && app
                                    .audio
                                    .sense
                                    .practice
                                    .as_ref()
                                    .is_some_and(|practice| practice.expected_request_id
                                        == self.last_request_id),
                            "next on last segment changed range"
                        );
                        self.note("next segment is disabled/no-op on the last segment", app);
                        app.handle(Action::AudioSenseGroupsPolicy(Policy::Loop), window, cx);
                        self.stage += 1;
                    }
                }
            }
            16 => {
                let practice_index = self.segment(app);
                let request = app
                    .audio
                    .sense
                    .practice
                    .as_ref()
                    .map(|practice| practice.expected_request_id)
                    .unwrap_or(0);
                if practice_index == Some(1)
                    && request > self.last_request_id
                    && Self::loaded(app)
                    && self.active_phase(app) == Some(PracticePhase::Playing)
                    && snap.position >= 8.0
                    && snap.position < 8.6
                {
                    self.last_request_id = request;
                    self.record(app, "loop reloaded segment 1");
                    self.note(
                        "Loop policy reloads the current segment at its native end",
                        app,
                    );
                    app.handle(Action::AudioSenseGroupsPolicy(Policy::Advance), window, cx);
                    self.stage += 1;
                }
            }
            17 => {
                if self.active_phase(app) == Some(PracticePhase::Ended)
                    && snap.eof
                    && snap.paused
                    && self.segment(app) == Some(1)
                {
                    ensure!(
                        app.audio.current_id == AUDIO_A
                            && app
                                .audio
                                .sense
                                .practice
                                .as_ref()
                                .is_some_and(|practice| practice.position_ms == 8_000),
                        "Advance on last segment wrapped or switched audio"
                    );
                    self.record(app, "advance last segment paused");
                    self.note(
                        "Advance pauses after the last segment without wrapping",
                        app,
                    );
                    window.focus(&app.focus, cx);
                    let key = KeyDownEvent {
                        keystroke: Keystroke::parse("left").expect("left key"),
                        is_held: false,
                        prefer_character_input: false,
                    };
                    ensure!(
                        app.handle_audio_arrow_key(&key, window, cx),
                        "left arrow not handled during practice"
                    );
                    self.stage += 1;
                }
            }
            18 => {
                if Self::loaded(app)
                    && self.active_phase(app) == Some(PracticePhase::Paused)
                    && self.segment(app) == Some(0)
                {
                    let practice = app.audio.sense.practice.as_ref().context("practice")?;
                    ensure!(
                        snap.range_request_id == practice.expected_request_id
                            && snap.position >= 0.
                            && snap.position < 0.4
                            && practice.position_ms == 0,
                        "left arrow did not select paused segment 0"
                    );
                    ensure!(
                        sense::load_progress(
                            &app.lib,
                            AUDIO_A,
                            self.saved_revision.as_deref().context("revision")?,
                        )?
                        .is_some_and(|progress| progress.segment_index
                            == 0
                            && progress.position_ms == 0),
                        "keyboard segment change did not persist progress"
                    );
                    self.last_request_id = practice.expected_request_id;
                    self.record(app, "keyboard left selected segment 0");
                    self.note(
                        "left arrow selects previous segment and persists paused intent",
                        app,
                    );
                    app.handle(Action::Play, window, cx);
                    self.stage += 1;
                }
            }
            19 => {
                let practice = app.audio.sense.practice.as_ref().context("practice")?;
                if self.focus_loaded(app)
                    && practice.segment_index == 1
                    && practice.phase == PracticePhase::Playing
                    && snap.position >= 8.0
                    && snap.position < 8.6
                {
                    ensure!(
                        practice.expected_request_id > self.last_request_id,
                        "Advance did not load next segment"
                    );
                    self.advance_seen_next = true;
                    self.last_request_id = practice.expected_request_id;
                    self.record(app, "advance crossed skipped gap to segment 1");
                    self.note(
                        "Advance crosses segment boundary automatically while playing",
                        app,
                    );
                    self.stage += 1;
                }
            }
            20 => {
                if self.advance_seen_next
                    && self.active_phase(app) == Some(PracticePhase::Ended)
                    && snap.eof
                    && snap.paused
                    && self.segment(app) == Some(1)
                {
                    ensure!(
                        app.audio.current_id == AUDIO_A,
                        "Advance ended by switching audio"
                    );
                    self.record(app, "advance last segment ended");
                    self.note(
                        "Advance pauses after last segment without audio switch",
                        app,
                    );
                    app.handle(Action::AudioSenseGroupsExit, window, cx);
                    self.stage += 1;
                }
            }
            21 => {
                if app.sense_active() || !app.media.snapshot.paused {
                    return Ok(false);
                }
                let position = app.media.snapshot.position;
                ensure!(
                    app.audio.current_id == AUDIO_A
                        && !app.media.snapshot.path.is_empty()
                        && (position - 8.0).abs() < 0.5
                        && app.audio.repeat_mode == PlaybackMode::Ab
                        && app.media.session.mode == PlaybackMode::Ab
                        && app.media.session.loop_a == Some(1.0)
                        && app.media.session.loop_b == Some(3.0),
                    "exit did not restore paused ordinary playback and A/B preference: position={position}, mode={:?}, repeat={:?}, loop={:?}",
                    app.media.session.mode,
                    app.audio.repeat_mode,
                    (app.media.session.loop_a, app.media.session.loop_b)
                );
                let saved_pos: Value = serde_json::from_str(
                    &app.lib
                        .setting("last_listening_position")
                        .context("ordinary position setting")?,
                )?;
                ensure!(
                    saved_pos["id"] == AUDIO_A
                        && (saved_pos["position"].as_f64().unwrap_or(0.) - 8.0).abs() < 0.6,
                    "exit did not update ordinary listening position"
                );
                self.record(app, "exited to ordinary playback with A/B");
                self.note(
                    "exit restores paused full-track playback, A/B and ordinary position",
                    app,
                );
                app.handle(Action::AudioSenseGroupsOpen, window, cx);
                self.stage += 1;
            }
            22 => {
                if Self::loaded(app)
                    && self.active_phase(app) == Some(PracticePhase::Paused)
                    && self.segment(app) == Some(1)
                {
                    let practice = app.audio.sense.practice.as_ref().context("practice")?;
                    ensure!(
                        practice.position_ms >= 8_000
                            && practice.position_ms < 16_000
                            && snap.position >= 8.0
                            && snap.position < 16.0,
                        "re-enter did not resume saved segment/progress"
                    );
                    self.record(app, "resumed saved segment 1");
                    self.note(
                        "re-enter resumes segment and position from saved progress",
                        app,
                    );
                    app.handle(Action::AudioBlind(true), window, cx);
                    self.stage += 1;
                }
            }
            23 => {
                if !app.sense_active() && app.audio.blind.enabled && snap.paused {
                    self.record(app, "blind mode exited practice");
                    self.note(
                        "blind listening exits active practice before hiding subtitles",
                        app,
                    );
                    app.handle(Action::AudioBlind(false), window, cx);
                    self.stage += 1;
                }
            }
            24 => {
                if !app.audio.blind.enabled {
                    app.handle(Action::AudioSenseGroupsOpen, window, cx);
                    ensure!(
                        app.sense_active(),
                        "saved result did not re-enter after blind"
                    );
                    self.stage += 1;
                }
            }
            25 => {
                if Self::loaded(app)
                    && self.active_phase(app) == Some(PracticePhase::Paused)
                    && self.segment(app) == Some(1)
                {
                    self.record(app, "re-entered before audio shortcut");
                    self.note("re-enter after blind resumes the saved segment", app);
                    app.handle(Action::AudioAdjacent(1), window, cx);
                    self.stage += 1;
                }
            }
            26 => {
                if app.audio.current_id == AUDIO_B
                    && app.audio.cues.len() == 2
                    && (snap.duration - 16.).abs() < 0.4
                {
                    ensure!(
                        !app.sense_active() && app.audio.sense.saved.is_none(),
                        "audio switch kept practice or reused another audio's result"
                    );
                    let progress = sense::load_progress(
                        &app.lib,
                        AUDIO_A,
                        self.saved_revision.as_deref().context("revision")?,
                    )?
                    .context("audio A progress after switch")?;
                    ensure!(
                        progress.segment_index == 1,
                        "audio switch did not persist audio A segment progress"
                    );
                    let path_a = text(
                        app.lib
                            .rows(
                                "SELECT audio_uri FROM listening_audios WHERE id=?",
                                &[AUDIO_A.to_string().into()],
                            )?
                            .first()
                            .context("audio A row")?,
                        "audio_uri",
                    );
                    let path_b = text(
                        app.lib
                            .rows(
                                "SELECT audio_uri FROM listening_audios WHERE id=?",
                                &[AUDIO_B.to_string().into()],
                            )?
                            .first()
                            .context("audio B row")?,
                        "audio_uri",
                    );
                    ensure!(
                        path_a == path_b,
                        "fixture audio paths were expected to match"
                    );
                    self.record(app, "same-path audio B loaded without sense result");
                    self.note("audio switch via Cmd/Ctrl+Right exits practice, flushes progress and isolates same-path IDs", app);
                    app.handle(Action::AudioAdjacent(-1), window, cx);
                    self.stage += 1;
                }
            }
            27 => {
                if app.audio.current_id == AUDIO_A
                    && app.audio.cues.len() == 2
                    && app.audio.sense.saved.is_some()
                {
                    self.note("switch back restores audio A saved result", app);
                    app.handle(Action::AudioSenseGroupsOpen, window, cx);
                    ensure!(app.sense_active(), "back to A did not re-enter practice");
                    self.stage += 1;
                }
            }
            28 => {
                if Self::loaded(app)
                    && self.active_phase(app) == Some(PracticePhase::Paused)
                    && self.segment(app) == Some(1)
                {
                    self.note(
                        "audio A re-entry kept saved sense progress after same-path switch",
                        app,
                    );
                    app.handle(Action::AudioSenseGroupsExit, window, cx);
                    self.stage += 1;
                }
            }
            29 => {
                if !app.sense_active() {
                    ensure!(app.audio.sense.saved.is_some(), "exit lost saved result");
                    app.handle(Action::AudioSenseGroupsDelete, window, cx);
                    ensure!(
                        window.has_active_dialog(cx),
                        "delete sense groups did not open confirmation"
                    );
                    self.stage += 1;
                }
            }
            30 => {
                if !window.has_active_dialog(cx) {
                    return Ok(false);
                }
                if !self.settle_render(window, cx) {
                    return Ok(false);
                }
                self.note(
                    "delete sense groups opens confirmation while keeping result",
                    app,
                );
                Self::key("escape", window, cx);
                self.stage += 1;
            }
            31 => {
                if window.has_active_dialog(cx) {
                    return Ok(false);
                }
                ensure!(
                    app.audio.sense.saved.is_some()
                        && matches!(
                            sense::load_set(&app.lib, AUDIO_A)?,
                            sense::SetLoad::Ready(_)
                        ),
                    "cancelled delete removed sense groups"
                );
                self.note("cancelling delete keeps the saved sense groups", app);
                app.handle(Action::AudioSenseGroupsDelete, window, cx);
                ensure!(
                    window.has_active_dialog(cx),
                    "second delete dialog did not open"
                );
                self.stage += 1;
            }
            32 => {
                if !window.has_active_dialog(cx) {
                    return Ok(false);
                }
                if !self.settle_render(window, cx) {
                    return Ok(false);
                }
                Self::key("enter", window, cx);
                self.stage += 1;
            }
            33 => {
                if window.has_active_dialog(cx) {
                    return Ok(false);
                }
                ensure!(
                    app.audio.sense.saved.is_none()
                        && !app.sense_active()
                        && matches!(sense::load_set(&app.lib, AUDIO_A)?, sense::SetLoad::None)
                        && sense::load_progress(
                            &app.lib,
                            AUDIO_A,
                            self.saved_revision.as_deref().context("revision")?,
                        )?
                        .is_none()
                        && sense::load_job(&app.lib, AUDIO_A)?.is_none(),
                    "confirmed delete left result, progress or job marker"
                );
                self.note(
                    "confirmed delete removes sense result, progress and job marker",
                    app,
                );
                self.record(app, "finished");
                self.report(true, None)?;
                return Ok(true);
            }
            _ => return Ok(true),
        }
        Ok(false)
    }
    fn focus_loaded(&self, app: &AppView) -> bool {
        let snap = app.media.snapshot.clone();
        Self::loaded(app)
            && app.audio.sense.practice.as_ref().is_some_and(|practice| {
                practice.lease == app.media.session.lease()
                    && snap.range_request_id == practice.expected_request_id
            })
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
        self.report(false, Some(error))
    }
    fn cleanup(&mut self, app: &mut AppView, _window: &mut Window, _cx: &mut Context<AppView>) {
        let _ = app.exit_audio_sense_groups(false);
        app.media.player.set("pause", "yes");
    }
}
