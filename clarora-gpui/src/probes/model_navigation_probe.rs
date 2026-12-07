//! Actual hidden AppView actions with isolated media and a held loopback model response.
//! Author self-check only; not physical-input, external-download or independent review evidence.
use crate::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::{Arc, atomic::AtomicBool},
    thread,
};

pub(crate) fn prepare(out: &Path) -> Result<Library> {
    let lib = ui_controller_probe::prepare(out)?;
    let mut third = lib
        .list("listening_audios")?
        .into_iter()
        .find(|r| text(r, "id") == "probe-audio-a")
        .context("audio fixture")?;
    third.insert("id".into(), json!("probe-audio-c"));
    third.insert("name".into(), json!("同组第二条"));
    lib.put("listening_audios", Value::Object(third))?;
    Ok(lib)
}

struct Fixture {
    host: String,
    release: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Fixture {
    fn new(fail: bool) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let host = format!("http://{}", listener.local_addr()?);
        let release = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let (go, end) = (release.clone(), stop.clone());
        let worker = thread::spawn(move || {
            while !end.load(Ordering::SeqCst) {
                let (mut stream, _) = match listener.accept() {
                    Ok(s) => s,
                    Err(_) => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let mut request = [0; 4096];
                let _ = stream.read(&mut request);
                if fail {
                    let _ = stream.write_all(
                        b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    break;
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 2097152\r\nConnection: close\r\n\r\n",
                );
                for index in 0..128 {
                    if index == 16 {
                        while !go.load(Ordering::SeqCst) && !end.load(Ordering::SeqCst) {
                            thread::sleep(Duration::from_millis(5));
                        }
                    }
                    if end.load(Ordering::SeqCst) || stream.write_all(&[42; 16384]).is_err() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                break;
            }
        });
        Ok(Self {
            host,
            release,
            stop,
            worker: Some(worker),
        })
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub(crate) struct Probe {
    out: PathBuf,
    started: Instant,
    stage: usize,
    fixture: Option<Fixture>,
    token: Option<Cancel>,
    foreground: Option<Cancel>,
    merged_id: String,
    audio_flow: Option<audio_subtitles_probe::Flow>,
    cases: Vec<Value>,
}
impl Probe {
    pub(crate) fn new(out: &Path) -> Self {
        Self {
            out: out.into(),
            started: Instant::now(),
            stage: 0,
            fixture: None,
            token: None,
            foreground: None,
            merged_id: String::new(),
            audio_flow: None,
            cases: vec![],
        }
    }
    fn report(&self, passed: bool, error: Option<String>) -> Result<()> {
        fs::write(
            self.out.join("model-navigation-report.json"),
            serde_json::to_vec_pretty(
                &json!({"passed":passed,"error":error,"stage":self.stage,"cases":self.cases,"hidden_native_window":true,"real_http_and_media":true,"independent_review":false,"physical_input_verified":false}),
            )?,
        )?;
        Ok(())
    }
    fn note(&mut self, name: &str, app: &AppView) {
        self.cases.push(json!({"case":name,"passed":true,"page":app.page,"audio":app.audio.current_id,"group":app.audio.practice_id,"video":app.video.path,"model_progress":app.tasks.models.progress,"foreground_active":app.tasks.foreground.is_running()}));
    }
    fn start(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
        fail: bool,
    ) -> Result<()> {
        self.fixture = Some(Fixture::new(fail)?);
        app.tasks.models.fixture = Some(self.fixture.as_ref().unwrap().host.clone());
        app.handle(Action::Models("medium.en".into()), window, cx);
        self.token = app.tasks.models.lane.cancel_token().cloned();
        ensure!(
            self.token.is_some(),
            "Models action did not start background download"
        );
        Ok(())
    }
    fn active(&self, app: &AppView, cx: &Context<AppView>) -> Result<()> {
        ensure!(
            app.tasks.models.lane.is_running()
                && !self.token.as_ref().unwrap().load(Ordering::SeqCst),
            "navigation cancelled model download"
        );
        ensure!(
            app.subtitle_task_banner(cx).is_some(),
            "global download banner missing"
        );
        Ok(())
    }
    fn step(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        ensure!(
            self.started.elapsed() < Duration::from_secs(120),
            "model navigation timed out stage {}",
            self.stage
        );
        match self.stage {
            0 => {
                app.media.player = Player::without_audio_device();
                self.start(app, window, cx, false)?;
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "model download occupies foreground lane"
                );
                self.note("model download has independent task lane", app);
            }
            1 => {
                if app
                    .tasks
                    .models
                    .progress
                    .as_ref()
                    .is_none_or(|p| p.downloaded == 0)
                {
                    return Ok(false);
                }
                self.active(app, cx)?;
                let token = app.tasks.models.lane.cancel_token().cloned().unwrap();
                app.handle(Action::TtsDownload, window, cx);
                ensure!(
                    Arc::ptr_eq(&token, app.tasks.models.lane.cancel_token().unwrap()),
                    "duplicate model download started"
                );
                self.note(
                    "ASR and Kokoro share only the model lane; duplicate is rejected",
                    app,
                );
                app.handle(Action::Page("video".into()), window, cx);
                let a = app.lib.root.join("media/resume-video.mp4");
                let b = app.lib.root.join("media/resume-other.mp4");
                app.video.series = Some(bilibili::Series {
                    title: "Model navigation".into(),
                    base: "https://www.bilibili.com/video/BV1xx411c7mD".into(),
                    requested: 0,
                    current: Some(0),
                    parts: vec![
                        bilibili::Part {
                            number: 1,
                            title: "A".into(),
                            duration: 12.,
                            path: Some(a),
                        },
                        bilibili::Part {
                            number: 2,
                            title: "B".into(),
                            duration: 12.,
                            path: Some(b.clone()),
                        },
                    ],
                });
                app.handle(Action::SelectPart(1), window, cx);
                ensure!(
                    app.video.series.as_ref().and_then(|s| s.current) == Some(1)
                        && app.video.path.as_ref() == Some(&b),
                    "download blocks actual SelectPart handler"
                );
                self.active(app, cx)?;
                self.note(
                    "video episode selection works during real HTTP download",
                    app,
                );
                app.handle(Action::Page("listening".into()), window, cx);
            }
            2 => {
                if app.audio.audios.is_empty() || app.chat.is_loading() {
                    return Ok(false);
                }
                app.handle(Action::Audio("probe-audio-c".into()), window, cx);
                ensure!(
                    app.audio.current_id == "probe-audio-c",
                    "explicit audio selection blocked"
                );
                self.active(app, cx)?;
                self.note("explicit audio selection preserves model progress", app);
                app.handle(Action::AudioPractice("probe-group-b".into()), window, cx);
                ensure!(
                    app.audio.practice_id == "probe-group-b"
                        && app.audio.current_id == "probe-audio-b",
                    "group/audio switching blocked"
                );
                self.note("switching practice group and target audio works", app);
                app.begin_scoped(
                    TaskScope::Application,
                    "并行前台任务",
                    |_, cancel, _| {
                        let (tx, rx) = mpsc::channel::<()>();
                        while !cancel.load(Ordering::SeqCst) {
                            let _ = rx.recv_timeout(Duration::from_millis(20));
                        }
                        drop(tx);
                        anyhow::bail!("已取消")
                    },
                );
                self.foreground = app.tasks.foreground.cancel_token().cloned();
                ensure!(
                    self.foreground.is_some(),
                    "foreground task cannot start while downloading"
                );
                ensure!(
                    app.tasks
                        .models
                        .progress
                        .as_ref()
                        .is_some_and(|p| p.downloaded > 0),
                    "foreground task cleared model progress"
                );
                app.handle(Action::Cancel, window, cx);
                ensure!(
                    self.foreground.as_ref().unwrap().load(Ordering::SeqCst),
                    "foreground cancel failed"
                );
                self.active(app, cx)?;
                self.note(
                    "foreground progress/cancel are independent from download",
                    app,
                );
            }
            3 => {
                if app.tasks.foreground.is_running() {
                    return Ok(false);
                }
                self.active(app, cx)?;
                self.fixture
                    .as_ref()
                    .unwrap()
                    .release
                    .store(true, Ordering::SeqCst);
            }
            4 => {
                if app.tasks.models.lane.is_running() {
                    return Ok(false);
                }
                ensure!(
                    app.tasks
                        .models
                        .notice
                        .as_ref()
                        .is_some_and(|n| n.state == TaskState::Succeeded),
                    "download did not succeed"
                );
                ensure!(
                    app.lib
                        .root
                        .join("models/ggml-medium.en.bin")
                        .metadata()?
                        .len()
                        == 2097152,
                    "model install incomplete"
                );
                ensure!(
                    app.audio.current_id == "probe-audio-b"
                        && app.audio.practice_id == "probe-group-b"
                        && app.page == "listening",
                    "completion changed learning selection"
                );
                self.note("atomic model completion preserves current media", app);
                app.handle(Action::DismissModelNotice, window, cx);
                ensure!(
                    app.tasks.models.notice.is_none(),
                    "download notice cannot be dismissed"
                );
                self.start(app, window, cx, false)?;
            }
            5 => {
                if app
                    .tasks
                    .models
                    .progress
                    .as_ref()
                    .is_none_or(|p| p.downloaded == 0)
                {
                    return Ok(false);
                }
                ensure!(
                    app.data.asr_models.contains("medium.en"),
                    "completed model availability was not refreshed"
                );
                ensure!(
                    app.audio.current_id == "probe-audio-b",
                    "asynchronous availability refresh changed current audio"
                );
                self.note(
                    "model availability refresh retains the learning selection",
                    app,
                );
                ensure!(
                    ai::load_config(&app.lib)?.engine == "compatible",
                    "download activated the local model"
                );
                let mut saved = ai::load_config(&app.lib)?;
                saved.asr_base_url = "https://legacy-asr.example.invalid/v1".into();
                saved.asr_model = "legacy-asr".into();
                ai::save(&app.lib, saved, "fixture-chat-key", "fixture-asr-key")?;
                let mut before: Value = serde_json::from_str(&app.lib.setting("ai_config")?)?;
                before["legacy_marker"] = json!("retain");
                app.lib.set_setting("ai_config", &before.to_string())?;
                // The full suite may leave a downloaded SenseVoice directory in
                // this fixture. This branch specifically exercises the
                // unavailable-model path, so make that precondition explicit.
                let unavailable = app.lib.root.join("models/sense-voice");
                if unavailable.exists() {
                    fs::remove_dir_all(&unavailable)?;
                }
                app.set(crate::InputKey::BaseUrl, "unsaved-api-draft", window, cx);
                app.set(crate::InputKey::DailyLimit, "123", window, cx);
                let limit = app.lib.setting("daily_limit")?;

                app.handle(Action::SelectModel("sense-voice".into()), window, cx);
                ensure!(
                    serde_json::from_str::<Value>(&app.lib.setting("ai_config")?)? == before
                        && app.value(crate::InputKey::Engine, cx) == "compatible",
                    "unavailable model changed configuration or draft: config={}, engine={}",
                    app.lib.setting("ai_config")?,
                    app.value(crate::InputKey::Engine, cx)
                );
                app.lib.db()?.execute_batch(
                    "CREATE TRIGGER reject_model_selection BEFORE UPDATE ON app_settings
                     WHEN NEW.key='ai_config' BEGIN SELECT RAISE(ABORT,'fixture write failure'); END;",
                )?;
                app.handle(Action::SelectModel("medium.en".into()), window, cx);
                ensure!(
                    serde_json::from_str::<Value>(&app.lib.setting("ai_config")?)? == before
                        && app.value(crate::InputKey::Engine, cx) == "compatible"
                        && app
                            .data
                            .saved_ai
                            .as_ref()
                            .is_some_and(|c| c.engine == "compatible"),
                    "failed write changed active model or draft"
                );
                app.lib
                    .db()?
                    .execute_batch("DROP TRIGGER reject_model_selection")?;
                self.note(
                    "unavailable model and write failure retain the active settings",
                    app,
                );

                app.refresh_view_data();
                app.handle(Action::SelectModel("medium.en".into()), window, cx);
                before["engine"] = json!("local");
                before["local_model"] = json!("medium.en");
                let reopened = Library::open(app.lib.root.clone())?;
                let (active, chat, asr) = ai::load(&reopened)?;
                ensure!(
                    serde_json::from_str::<Value>(&reopened.setting("ai_config")?)? == before
                        && active.engine == "local"
                        && active.local_model == "medium.en"
                        && chat == "fixture-chat-key"
                        && asr == "fixture-asr-key"
                        && app.data.saved_ai.as_ref().is_some_and(|c| {
                            c.engine == "local" && c.local_model == "medium.en"
                        })
                        && app.value(crate::InputKey::Engine, cx) == "local"
                        && app.value(crate::InputKey::LocalModel, cx) == "medium.en"
                        && app.value(crate::InputKey::BaseUrl, cx) == "unsaved-api-draft"
                        && app.value(crate::InputKey::DailyLimit, cx) == "123"
                        && reopened.setting("daily_limit")? == limit,
                    "selection did not immediately persist only the model and engine"
                );
                let unrelated_before = app.lib.setting("tts_voice")?;
                let engine_before = app.value(crate::InputKey::Engine, cx);
                let model_before = app.value(crate::InputKey::LocalModel, cx);
                app.set(crate::InputKey::DailyLimit, "7", window, cx);
                app.handle(Action::SaveDailyLimit, window, cx);
                ensure!(
                    app.lib.setting("new_cards_per_day")? == "7"
                        && app.lib.setting("daily_limit")? == "7"
                        && app.lib.setting("tts_voice")? == unrelated_before
                        && app.value(crate::InputKey::Engine, cx) == engine_before
                        && app.value(crate::InputKey::LocalModel, cx) == model_before,
                    "saving daily limit changed unrelated settings"
                );
                let config_before = serde_json::from_str::<Value>(&app.lib.setting("ai_config")?)?;
                let can_save_transcription = app.data.saved_ai.is_some();
                if can_save_transcription {
                    // An invalid value in the daily-limit area must not block
                    // saving transcription settings.
                    app.set(crate::InputKey::DailyLimit, "not-a-number", window, cx);
                    app.handle(Action::SaveDailyLimit, window, cx);
                    ensure!(
                        app.lib.setting("new_cards_per_day")? == "7",
                        "invalid daily limit changed the stored value"
                    );
                    app.set(crate::InputKey::Engine, "local", window, cx);
                    app.set(crate::InputKey::LocalModel, "medium.en", window, cx);
                    app.handle(Action::SaveTranscription, window, cx);
                    let saved: Value = serde_json::from_str(&app.lib.setting("ai_config")?)?;
                    ensure!(
                        saved["engine"] == json!("local")
                            && saved["local_model"] == json!("medium.en")
                            && saved["base_url"] == config_before["base_url"]
                            && saved["credential_id"] == config_before["credential_id"]
                            && app.lib.setting("new_cards_per_day")? == "7"
                            && app.lib.setting("tts_voice")? == unrelated_before,
                        "transcription save changed unrelated settings"
                    );
                }
                let prior_config = ai::load_config(&app.lib)?;
                let mut legacy_asr = prior_config.clone();
                legacy_asr.asr_base_url = "https://legacy-asr.example.invalid/v1".into();
                legacy_asr.asr_model = "legacy-asr".into();
                legacy_asr.asr_credential_id = legacy_asr.credential_id.clone();
                app.lib
                    .set_setting("ai_config", &serde_json::to_string(&legacy_asr)?)?;
                app.set(crate::InputKey::Engine, "compatible", window, cx);
                app.handle(Action::SaveTranscription, window, cx);
                let shared_asr = ai::load_config(&app.lib)?;
                ensure!(
                    shared_asr.asr_base_url == shared_asr.base_url
                        && shared_asr.asr_model == shared_asr.model
                        && shared_asr.asr_credential_id.is_empty()
                        && shared_asr.shared_key_source == Some(ai::CredentialSource::Chat),
                    "切换为共享远端转写仍保留旧独立凭证引用"
                );
                self.note(
                    "remote transcription shares the current chat connection and credential",
                    app,
                );
                app.lib
                    .set_setting("ai_config", &serde_json::to_string(&prior_config)?)?;
                app.data.saved_ai = Some(prior_config.clone());
                app.set(
                    crate::InputKey::Engine,
                    prior_config.engine.clone(),
                    window,
                    cx,
                );
                app.set(
                    crate::InputKey::LocalModel,
                    prior_config.local_model.clone(),
                    window,
                    cx,
                );
                self.note(
                    "daily limit and transcription save only their own fields",
                    app,
                );
                self.note(
                    "model choice activates immediately and preserves other settings",
                    app,
                );
                app.begin_scoped(
                    TaskScope::Application,
                    "与取消模型并行",
                    |_, cancel, _| {
                        let (tx, rx) = mpsc::channel::<()>();
                        while !cancel.load(Ordering::SeqCst) {
                            let _ = rx.recv_timeout(Duration::from_millis(20));
                        }
                        drop(tx);
                        anyhow::bail!("已取消")
                    },
                );
                self.foreground = app.tasks.foreground.cancel_token().cloned();
                app.handle(Action::CancelModel, window, cx);
                ensure!(
                    self.token.as_ref().unwrap().load(Ordering::SeqCst)
                        && !self.foreground.as_ref().unwrap().load(Ordering::SeqCst),
                    "model cancel affected foreground"
                );
                self.note("model cancel leaves foreground task running", app);
            }
            6 => {
                if app.tasks.models.lane.is_running() {
                    return Ok(false);
                }
                ensure!(
                    app.data
                        .saved_ai
                        .as_ref()
                        .is_some_and(|c| { c.engine == "local" && c.local_model == "medium.en" }),
                    "background refresh reverted the active model"
                );
                ensure!(
                    app.tasks
                        .models
                        .notice
                        .as_ref()
                        .is_some_and(|n| n.state == TaskState::Cancelled),
                    "cancel state missing"
                );
                ensure!(
                    app.lib
                        .root
                        .join("models/ggml-medium.en.bin")
                        .metadata()?
                        .len()
                        == 2097152
                        && !app.lib.root.join("models/ggml-medium.en.part").exists(),
                    "cancel overwrote model or leaked partial file"
                );
                self.note(
                    "cancel preserves installed model and removes partial download",
                    app,
                );
                app.handle(Action::Cancel, window, cx);
            }
            7 => {
                if app.tasks.foreground.is_running() {
                    return Ok(false);
                }
                self.start(app, window, cx, true)?;
            }
            8 => {
                if app.tasks.models.lane.is_running() {
                    return Ok(false);
                }
                ensure!(
                    app.tasks
                        .models
                        .notice
                        .as_ref()
                        .is_some_and(|n| n.state == TaskState::Failed && n.detail.contains("403")),
                    "HTTP failure not visible"
                );
                ensure!(
                    app.page == "listening" && app.audio.current_id == "probe-audio-b",
                    "failure changed media"
                );
                self.note(
                    "HTTP failure releases download lane without changing media",
                    app,
                );
                app.handle(Action::DismissModelNotice, window, cx);
                self.start(app, window, cx, false)?;
            }
            9 => {
                if app.tasks.models.progress.is_none() {
                    return Ok(false);
                }
                let token = app.tasks.models.lane.cancel_token().cloned().unwrap();
                let models = std::mem::take(&mut app.tasks.models);
                drop(models);
                ensure!(
                    token.load(Ordering::SeqCst),
                    "model owner drop did not cancel download"
                );
                self.note("dropping app-owned model task cancels download", app);
                app.handle(Action::Page("library".into()), window, cx);
                app.handle(Action::Practice("probe-group-a".into()), window, cx);
            }
            10 => {
                if app.audio.practice_id != "probe-group-a" || app.audio.audios.len() != 3 {
                    return Ok(false);
                }
                app.audio.library.sort = 1;
                app.audio.library.batch = true;
                app.audio.checked = std::collections::BTreeSet::from([
                    "probe-audio-a".into(),
                    "probe-audio-c".into(),
                ]);
                app.handle(Action::MergeAudios, window, cx);
                ensure!(
                    app.tasks.foreground.is_running()
                        && app.tasks.foreground.scope() == TaskScope::Application,
                    "actual merge action did not start application task"
                );
                let token = app.tasks.foreground.cancel_token().cloned().unwrap();
                app.handle(Action::Page("settings".into()), window, cx);
                ensure!(!token.load(Ordering::SeqCst), "page switch cancelled merge");
                self.note("actual selected-audio merge continues across modules", app);
            }
            11 => {
                if app.tasks.foreground.is_running() || app.audio.audios.len() != 4 {
                    return Ok(false);
                }
                self.merged_id = app.audio.library.selected.clone();
                ensure!(
                    app.audio.library.merges.source_count(&self.merged_id) == 2
                        && app.audio.checked.is_empty()
                        && !app.audio.library.batch,
                    "merge completion did not select study version or clear selection"
                );
                app.handle(Action::Page("listening".into()), window, cx);
                app.handle(Action::AudioPractice("probe-group-a".into()), window, cx);
                ensure!(
                    app.audio.current_id == self.merged_id,
                    "group study did not prefer merged version"
                );
                ensure!(
                    app.audio
                        .library
                        .merges
                        .learning(&app.audio.audios, "probe-group-a")
                        .len()
                        == 1,
                    "learning catalog still includes originals"
                );
                self.note(
                    "merge completion and group learning select merged version",
                    app,
                );
                app.handle(Action::Page("settings".into()), window, cx);
                app.handle(Action::Page("listening".into()), window, cx);
            }
            12 => {
                if app.loads.restore_pending {
                    return Ok(false);
                }
                ensure!(
                    app.audio.current_id == self.merged_id,
                    "cross-module restore returned to original"
                );
                app.handle(Action::Audio("probe-audio-a".into()), window, cx);
                ensure!(
                    app.audio.current_id == self.merged_id,
                    "explicit stale source ID bypassed merged study version"
                );
                self.note(
                    "restoring and selecting an original resolves to merged learning version",
                    app,
                );
                app.handle(Action::LibraryShowSources, window, cx);
            }
            13 => {
                ensure!(
                    app.audio.library.show_sources,
                    "show-originals action failed"
                );
                ensure!(
                    app.audio
                        .library
                        .visible(&app.audio.audios, "probe-group-a", "")
                        .len()
                        == 3
                        && app
                            .audio
                            .library
                            .merges
                            .learning(&app.audio.audios, "probe-group-a")
                            .len()
                            == 1,
                    "show-originals changed study queue"
                );
                app.handle(Action::LibraryShowSources, window, cx);
                ensure!(
                    app.audio
                        .library
                        .visible(&app.audio.audios, "probe-group-a", "")
                        .len()
                        == 1,
                    "hide-originals action failed"
                );
                self.note(
                    "originals remain manageable while learning queue stays deduplicated",
                    app,
                );
                app.data.saved_ai = Some(clarora_gpui::ai::Config {
                    engine: "local".into(),
                    local_model: "small".into(),
                    ..Default::default()
                });
                app.data.asr_models.clear();
                app.data.asr_models.insert("medium.en".into());
                app.data.asr_models.insert("large-v3-turbo".into());
                let (stronger, current) = app
                    .stronger_local_model()
                    .context("stronger model missing")?;
                ensure!(
                    stronger.id == "large-v3-turbo"
                        && stronger.language == "auto"
                        && current == "small",
                    "stronger model routing chose {} from {current}",
                    stronger.id
                );
                app.data.asr_models.remove("large-v3-turbo");
                ensure!(
                    app.stronger_local_model().is_none(),
                    "auto-language transcript was offered English-only medium.en"
                );
                app.data.saved_ai = Some(clarora_gpui::ai::Config {
                    engine: "local".into(),
                    local_model: "small.en".into(),
                    ..Default::default()
                });
                app.data.asr_models.clear();
                app.data.asr_models.insert("large-v3-turbo".into());
                ensure!(
                    app.stronger_local_model()
                        .is_some_and(|(model, _)| model.id == "large-v3-turbo"),
                    "English-only transcript did not accept multilingual large-v3-turbo"
                );
                app.data.saved_ai = Some(clarora_gpui::ai::Config {
                    engine: "compatible".into(),
                    local_model: "small.en".into(),
                    ..Default::default()
                });
                app.data.asr_models.insert("medium.en".into());
                ensure!(
                    app.stronger_local_model().is_none(),
                    "remote transcription was offered a local model override"
                );
                self.note(
                    "stronger subtitle action keeps model language and avoids SQLite in render",
                    app,
                );
                self.audio_flow = Some(audio_subtitles_probe::Flow::new());
            }
            14 => {
                if let Some(cases) = self
                    .audio_flow
                    .as_mut()
                    .context("audio flow missing")?
                    .step(app, window, cx)?
                {
                    self.cases.extend(cases);
                    self.report(true, None)?;
                    return Ok(true);
                }
                return Ok(false);
            }
            _ => {}
        }
        self.stage += 1;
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
        self.report(false, Some(error))
    }
}
