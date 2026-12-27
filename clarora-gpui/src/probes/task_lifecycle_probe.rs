//! Actual AppView task delivery and navigation with an isolated SQLite library.
//! Failure cases A-01..T-10 were recorded before implementation.
use crate::*;
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

/// Loopback chat completion fixture that holds a Skill extraction request
/// open until the test releases it, so background behavior can be asserted
/// while the task is genuinely in flight.
struct SkillFixture {
    host: String,
    address: String,
    arrived: Arc<AtomicBool>,
    release: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
    request: Arc<Mutex<String>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl SkillFixture {
    fn start() -> Result<Self> {
        Self::start_with(json!([{
            "title": "reference desk",
            "summary": "图书馆或机构的问询台、服务台。",
            "examples": [
                "Ask at the reference desk.",
                "The reference desk can help you find the book.",
                "Please return this form to the reference desk.",
            ],
            "patterns": ["reference desk"],
            "sources": [1]
        }]))
    }
    fn start_with(draft: Value) -> Result<Self> {
        let content = serde_json::to_string(&draft)?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?.to_string();
        let host = format!("http://{address}");
        let arrived = Arc::new(AtomicBool::new(false));
        let release = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(None));
        let request = Arc::new(Mutex::new(String::new()));
        let (seen, go, end) = (arrived.clone(), release.clone(), stop.clone());
        let error_out = error.clone();
        let request_out = request.clone();
        let worker = thread::spawn(move || {
            let result = (|| -> Result<()> {
                while !end.load(Ordering::SeqCst) {
                    let (mut stream, _) = match listener.accept() {
                        Ok(pair) => pair,
                        Err(_) => {
                            thread::sleep(Duration::from_millis(5));
                            continue;
                        }
                    };
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                    let mut input = vec![];
                    let mut block = [0; 16384];
                    let split = loop {
                        let n = stream.read(&mut block)?;
                        ensure!(n > 0, "skill fixture request closed");
                        input.extend_from_slice(&block[..n]);
                        ensure!(
                            input.len() < 4 * 1024 * 1024,
                            "skill fixture request too large"
                        );
                        if let Some(index) =
                            input.windows(4).position(|window| window == b"\r\n\r\n")
                        {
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
                        let n = stream.read(&mut block)?;
                        ensure!(n > 0, "skill fixture body closed");
                        input.extend_from_slice(&block[..n]);
                    }
                    *request_out.lock().unwrap() =
                        String::from_utf8_lossy(&input[split..]).into_owned();
                    seen.store(true, Ordering::SeqCst);
                    while !go.load(Ordering::SeqCst) && !end.load(Ordering::SeqCst) {
                        thread::sleep(Duration::from_millis(5));
                    }
                    if end.load(Ordering::SeqCst) {
                        break;
                    }
                    let body = json!({
                        "choices": [{
                            "message": {"content": content.clone()},
                            "finish_reason": "stop"
                        }]
                    })
                    .to_string();
                    write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )?;
                    stream.flush()?;
                    break;
                }
                Ok(())
            })();
            if let Err(error) = result {
                *error_out.lock().unwrap() = Some(format!("{error:#}"));
            }
        });
        Ok(Self {
            host,
            address,
            arrived,
            release,
            stop,
            error,
            request,
            worker: Some(worker),
        })
    }
    fn arrived(&self) -> bool {
        self.arrived.load(Ordering::SeqCst)
    }
    fn request_contains(&self, needle: &str) -> bool {
        self.request
            .lock()
            .map(|body| body.contains(needle))
            .unwrap_or(false)
    }
    fn release(&self) {
        self.release.store(true, Ordering::SeqCst);
    }
    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(&self.address);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if let Some(error) = self.error.lock().unwrap().take() {
            eprintln!("skill fixture error: {error}");
        }
    }
}
impl Drop for SkillFixture {
    fn drop(&mut self) {
        self.stop();
    }
}

pub(crate) fn prepare(out: &Path) -> Result<Library> {
    let lib = Library::open(out.join("library"))?;
    lib.set_setting("last_page", "settings")?;
    lib.set_setting("assistant_enabled", "true")?;
    lib.set_setting(
        "ai_config",
        &json!({"engine":"compatible","base_url":"http://127.0.0.1:9/v1","model":"task-fixture"})
            .to_string(),
    )?;
    Ok(lib)
}
pub(crate) struct Probe {
    out: PathBuf,
    stage: u8,
    started: Instant,
    cases: Vec<Value>,
    request: Option<clarora_gpui::chat_store::Request>,
    token: Option<Cancel>,
    skill_fixture: Option<SkillFixture>,
}
impl Probe {
    pub(crate) fn new(out: &Path) -> Self {
        Self {
            out: out.into(),
            stage: 0,
            started: Instant::now(),
            cases: vec![],
            request: None,
            token: None,
            skill_fixture: None,
        }
    }
    fn report(&self, passed: Option<bool>, error: Option<String>) -> Result<()> {
        fs::write(
            self.out.join("task-lifecycle-report.json"),
            serde_json::to_vec_pretty(&json!({
                "passed":passed,"error":error,"stage":self.stage,"cases":self.cases,
                "actual_appview_handlers":true,"isolated_sqlite":true,"external_ai_called":false,
                "physical_input_verified":false,"elapsed_ms":self.started.elapsed().as_millis(),
                "replay":["clarora-gpui","--task-lifecycle-check","<new-empty-evidence-directory>"]
            }))?,
        )?;
        Ok(())
    }
    fn record(&mut self, name: &str, app: &AppView) -> Result<()> {
        self.cases
            .push(json!({"case":name,"passed":true,"page":app.page,
            "foreground":app.tasks.foreground.current_id().map(|id|id.value()),
            "chat_running":app.chat.running,"status":app.status}));
        self.report(None, None)
    }
    fn install_skill_fixture(&mut self, app: &mut AppView) -> Result<()> {
        if let Some(mut fixture) = self.skill_fixture.take() {
            fixture.stop();
        }
        let fixture = SkillFixture::start()?;
        let host = fixture.host.clone();
        self.skill_fixture = Some(fixture);
        app.lib.set_setting(
            "ai_config",
            &json!({
                "engine": "compatible",
                "base_url": host,
                "model": "skill-fixture"
            })
            .to_string(),
        )?;
        Ok(())
    }
    fn wait_for_cancel(
        lib: Library,
        token: Cancel,
        report: task_runtime::Reporter<TaskUpdate, Outcome>,
    ) -> Result<Outcome> {
        while !token.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        lib.set_setting("cancel_and_wait_cleaned", "yes")?;
        let _ = report.send(TaskUpdate::SubtitleProgress(
            "late cancelled progress".into(),
        ));
        anyhow::bail!("fixture cancellation")
    }
    fn check(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        ensure!(
            self.started.elapsed() < Duration::from_secs(20),
            "task lifecycle timeout at stage {}",
            self.stage
        );
        match self.stage {
            0 => {
                if app.chat.is_loading() || app.chat.context != app.chat_context_key(cx) {
                    return Ok(false);
                }
                app.chat.output = "keep live chat output".into();
                self.request = Some(app.chat.begin_request());
                app.begin("ordinary task", |lib, _, _| {
                    lib.set_setting("ordinary_task_committed", "yes")?;
                    Ok(Outcome::Output("ordinary task result".into()))
                });
                ensure!(
                    app.tasks.chat_request.is_none(),
                    "ordinary task captured an unrelated chat request"
                );
                self.record("ordinary task explicitly has no chat correlation", app)?;
            }
            1 => {
                if app.tasks.foreground.is_running() || app.chat.is_loading() {
                    return Ok(false);
                }
                ensure!(
                    app.chat.accepts(self.request.as_ref().unwrap())
                        && app.chat.output == "keep live chat output"
                        && app.output == "ordinary task result"
                        && app.lib.setting("ordinary_task_committed")? == "yes",
                    "ordinary completion finished or overwrote live chat"
                );
                self.record(
                    "ordinary completion preserves unrelated live chat and its output",
                    app,
                )?;
                app.chat.finish_request(self.request.as_ref().unwrap());
                app.begin_subtitle("material fixture", "waiting", Self::wait_for_cancel);
                self.token = app.tasks.foreground.cancel_token().cloned();
                let id = app.tasks.foreground.current_id();
                app.begin("must be refused", |_, _, _| {
                    Ok(Outcome::Message("wrong task".into()))
                });
                ensure!(
                    app.tasks.foreground.current_id() == id,
                    "busy start replaced active material task"
                );
                self.record("busy start keeps the active task identity", app)?;
                app.handle(Action::Page("stats".into()), window, cx);
                ensure!(
                    self.token.as_ref().unwrap().load(Ordering::SeqCst),
                    "material task survived page leave"
                );
                self.record("page leave requests cancellation for material scope", app)?;
            }
            2 => {
                if app.tasks.foreground.is_running() {
                    return Ok(false);
                }
                ensure!(
                    app.tasks
                        .notice
                        .as_ref()
                        .is_some_and(|n| n.state == TaskState::Cancelled
                            && n.detail != "late cancelled progress"),
                    "late progress replaced terminal cancellation"
                );
                self.record("cancelled progress cannot overwrite terminal notice", app)?;
                app.begin_scoped(
                    TaskScope::Application,
                    "application fixture",
                    Self::wait_for_cancel,
                );
                self.token = app.tasks.foreground.cancel_token().cloned();
                let id = app.tasks.foreground.current_id();
                app.handle(Action::Page("pdf".into()), window, cx);
                ensure!(
                    app.page == "pdf"
                        && app.tasks.foreground.current_id() == id
                        && !self.token.as_ref().unwrap().load(Ordering::SeqCst)
                        && app.subtitle_task_banner(cx).is_some(),
                    "application task or progress did not survive navigation"
                );
                self.record(
                    "application scope and global progress survive navigation",
                    app,
                )?;
                app.handle(Action::Cancel, window, cx);
                ensure!(
                    self.token.as_ref().unwrap().load(Ordering::SeqCst),
                    "cancel action missed application lane"
                );
                ensure!(
                    app.tasks.foreground.cancel_and_wait(Duration::from_secs(2))
                        && app.lib.setting("cancel_and_wait_cleaned")? == "yes",
                    "cancel_and_wait returned before worker cleanup completed"
                );
                self.record(
                    "cancel_and_wait waits for the cancelled worker to return",
                    app,
                )?;
            }
            3 => {
                if app.tasks.foreground.is_running() {
                    return Ok(false);
                }
                app.begin_subtitle("panic fixture", "waiting", |_, _, _| -> Result<Outcome> {
                    panic!("isolated foreground panic")
                });
            }
            4 => {
                if app.tasks.foreground.is_running() {
                    return Ok(false);
                }
                ensure!(
                    app.tasks
                        .notice
                        .as_ref()
                        .is_some_and(|n| n.state == TaskState::Failed),
                    "panic left task active or hid failure"
                );
                self.record(
                    "worker panic produces failed notice and releases foreground lane",
                    app,
                )?;
                app.begin("after panic", |lib, _, _| {
                    lib.set_setting("task_after_panic", "yes")?;
                    Ok(Outcome::Message("recovered foreground".into()))
                });
            }
            5 => {
                if app.tasks.foreground.is_running() || app.chat.is_loading() {
                    return Ok(false);
                }
                ensure!(
                    Library::open(app.lib.root.clone())?.setting("task_after_panic")? == "yes",
                    "foreground could not commit after panic"
                );
                self.record("new task can commit and reopen SQLite after panic", app)?;
                let old = app.chat.begin_request();
                app.begin_chat_task(
                    TaskScope::Application,
                    "old chat fixture",
                    old.clone(),
                    |_, _, _| Ok(Outcome::Output("stale chat answer".into())),
                );
                self.request = Some(app.chat.begin_request());
                app.chat.output = "new request output".into();
            }
            6 => {
                if app.tasks.foreground.is_running() || app.chat.is_loading() {
                    return Ok(false);
                }
                ensure!(
                    app.chat.output == "new request output"
                        && app.chat.accepts(self.request.as_ref().unwrap()),
                    "old completed chat painted or finished a new request"
                );
                self.record(
                    "stale chat completion cannot paint or finish a newer request",
                    app,
                )?;
                app.chat.finish_request(self.request.as_ref().unwrap());
                app.handle(Action::Page("video".into()), window, cx);
                app.handle(Action::VideoImport, window, cx);
                ensure!(
                    window.has_active_dialog(cx),
                    "video import did not open a dialog"
                );
                window.close_dialog(cx);

                let mut videos = video_library::Collection::load(&app.lib)?;
                videos.create_group("Download target")?;
                videos.create_group("Other group")?;
                videos.save(&app.lib)?;
                app.video.collection = videos;
                app.handle(Action::VideoGroupFilter("Other group".into()), window, cx);
                let origin = app.media.session.revision();
                let downloaded = app.lib.root.join("downloads/youtube-fixture.mp4");
                fs::write(&downloaded, b"fixture")?;
                let task = app.tasks.foreground.begin(TaskScope::Application)?;
                let report = crate::task_controller::video_download_reporter(&task.reporter());
                use process::VideoDownloadProgress::{Downloading, Finalizing};
                let progress = Downloading {
                    audio: false,
                    downloaded: 30,
                    total: Some(100),
                };
                report(progress);
                app.poll_tasks(window, cx);
                ensure!(
                    app.tasks.video_download_progress == Some(progress)
                        && app.subtitle_task_banner(cx).is_some(),
                    "video download progress did not reach the native task card"
                );
                report(Finalizing);
                report(progress);
                app.poll_tasks(window, cx);
                ensure!(
                    app.tasks.video_download_progress == Some(Finalizing),
                    "late transfer progress overwrote the finalizing stage"
                );
                task.reporter()
                    .send(TaskUpdate::VideoDownloadProgress(None))
                    .map_err(|()| anyhow::anyhow!("batch reset reporter closed"))?;
                report(progress);
                app.poll_tasks(window, cx);
                ensure!(
                    app.tasks.video_download_progress == Some(progress),
                    "next video did not clear the previous item's finalizing state"
                );
                task.complete(Ok(Outcome::VideoDownloaded(
                    downloaded.clone(),
                    None,
                    origin,
                    "Download target".into(),
                    process::VideoSource::YouTube,
                )));
                app.poll_tasks(window, cx);
                ensure!(
                    app.video.group == "Other group"
                        && video_library::Collection::load(&app.lib)?
                            .active()
                            .is_some_and(|video| video.path == downloaded
                                && video.group == "Download target"),
                    "YouTube result was saved in the current filter instead of the import group"
                );
                self.record(
                    "YouTube completion selects the video and retains the import group",
                    app,
                )?;
                ensure!(
                    app.tasks.video_download_progress.is_none(),
                    "progress survived task completion"
                );
                self.record(
                    "YouTube progress reaches the task card and clears on completion",
                    app,
                )?;
                // An import confirmed before a group rename/deletion resolves
                // through the stored alias at completion time.
                app.video
                    .group_aliases
                    .insert("Download target".into(), "Renamed target".into());
                let mut renamed = video_library::Collection::load(&app.lib)?;
                renamed.rename_group("Download target", "Renamed target")?;
                renamed.save(&app.lib)?;
                app.video.collection = renamed;
                let renamed_file = app.lib.root.join("downloads/renamed-fixture.mp4");
                fs::write(&renamed_file, b"renamed fixture")?;
                let task = app.tasks.foreground.begin(TaskScope::Application)?;
                task.complete(Ok(Outcome::VideoDownloaded(
                    renamed_file.clone(),
                    None,
                    origin,
                    "Download target".into(),
                    process::VideoSource::YouTube,
                )));
                app.poll_tasks(window, cx);
                ensure!(
                    video_library::Collection::load(&app.lib)?
                        .active()
                        .is_some_and(|video| video.group == "Renamed target"),
                    "renamed import target was not followed"
                );
                self.record("in-flight import follows the renamed target group", app)?;
                app.video
                    .group_aliases
                    .insert("Renamed target".into(), String::new());
                let mut deleted = video_library::Collection::load(&app.lib)?;
                deleted.remove_group("Renamed target")?;
                deleted.save(&app.lib)?;
                app.video.collection = deleted;
                let deleted_file = app.lib.root.join("downloads/deleted-target-fixture.mp4");
                fs::write(&deleted_file, b"deleted target fixture")?;
                let task = app.tasks.foreground.begin(TaskScope::Application)?;
                task.complete(Ok(Outcome::VideoDownloaded(
                    deleted_file,
                    None,
                    origin,
                    "Download target".into(),
                    process::VideoSource::YouTube,
                )));
                app.poll_tasks(window, cx);
                ensure!(
                    video_library::Collection::load(&app.lib)?
                        .active()
                        .is_some_and(|video| video.group.is_empty()),
                    "deleted import target did not fall back to ungrouped"
                );
                self.record(
                    "in-flight import falls back to ungrouped after target deletion",
                    app,
                )?;
                app.video.import_draft = Some(app_state::VideoImportDraft {
                    raw: "https://www.bilibili.com/video/BV1xx411c7mD?p=2".into(),
                    normalized: Some("https://www.bilibili.com/video/BV1xx411c7mD?p=2".into()),
                    part: Some(1),
                    group: "Download target".into(),
                });
                app.video.import_active = true;
                let task = app.tasks.foreground.begin(TaskScope::Application)?;
                task.complete(Err("fixture import failure".into()));
                app.poll_tasks(window, cx);
                ensure!(
                    app.video.import_recovery.as_ref().is_some_and(
                        |draft| draft.part == Some(1) && draft.group == "Download target"
                    ),
                    "failed import lost its part or target group"
                );
                ensure!(
                    app.subtitle_task_banner(cx).is_some(),
                    "failed import recovery card is missing"
                );
                app.handle(Action::Page("listening".into()), window, cx);
                app.handle(Action::VideoImportEdit, window, cx);
                ensure!(
                    app.page == "video" && window.has_active_dialog(cx),
                    "editing a failed import did not switch to video and open the dialog"
                );
                window.close_dialog(cx);
                app.handle(Action::VideoImport, window, cx);
                ensure!(
                    app.page == "video" && window.has_active_dialog(cx),
                    "normal import entry did not reopen the failed draft"
                );
                window.close_dialog(cx);
                self.record(
                    "failed import keeps link, selected part and group for editing",
                    app,
                )?;
                app.handle(Action::DismissVideoImport, window, cx);
                ensure!(
                    app.video.import_recovery.is_none(),
                    "dismissing import recovery retained its parameters"
                );
                let mut stable_groups = video_library::Collection::load(&app.lib)?;
                stable_groups.create_group("甲")?;
                stable_groups.create_group("待删除组")?;
                let deleted_video = app.lib.root.join("media/group-delete.mp4");
                fs::write(&deleted_video, b"group delete fixture")?;
                stable_groups.add_in_group(
                    std::slice::from_ref(&deleted_video),
                    None,
                    "待删除组",
                )?;
                stable_groups.save(&app.lib)?;
                app.video.collection = stable_groups;
                app.video.group = "待删除组".into();
                app.handle(Action::VideoGroupDelete, window, cx);
                ensure!(
                    window.has_active_dialog(cx),
                    "视频分组删除没有打开带视频选项的确认框"
                );
                window.close_dialog(cx);
                app.video.group.clear();
                app.delete_video_group_and_videos("待删除组", window, cx)?;
                ensure!(
                    video_library::Collection::load(&app.lib)?
                        .items
                        .iter()
                        .all(|video| video.group != "待删除组")
                        && deleted_video.is_file(),
                    "删除分组和视频后仍有收藏，或删除了视频文件"
                );
                self.record(
                    "deleting a video group can remove its favorites and keeps files",
                    app,
                )?;
                let group_draft = app_state::VideoImportDraft {
                    raw: "https://www.bilibili.com/video/BV1xx411c7mD".into(),
                    normalized: Some("https://www.bilibili.com/video/BV1xx411c7mD".into()),
                    part: None,
                    group: "甲".into(),
                };
                app.video.import_draft = Some(group_draft.clone());
                app.video.import_recovery = Some(group_draft);
                app.rename_video_group("甲", "乙")?;
                ensure!(
                    app.video
                        .import_recovery
                        .as_ref()
                        .is_some_and(|draft| draft.group == "乙"),
                    "renaming a group did not update the failed import draft"
                );
                let mut recreated = video_library::Collection::load(&app.lib)?;
                recreated.create_group("甲")?;
                recreated.save(&app.lib)?;
                app.video.collection = recreated;
                app.video.import_active = true;
                ensure!(
                    app.resolve_import_group("甲") == "乙",
                    "a recreated same-name group captured an older import"
                );
                app.video.import_active = false;
                app.delete_video_group("乙")?;
                ensure!(
                    app.video
                        .import_recovery
                        .as_ref()
                        .is_some_and(|draft| draft.group.is_empty()),
                    "deleting a group did not clear the failed import draft"
                );
                let mut recreated_again = video_library::Collection::load(&app.lib)?;
                recreated_again.create_group("乙")?;
                recreated_again.save(&app.lib)?;
                app.video.collection = recreated_again;
                app.video.import_active = true;
                ensure!(
                    app.resolve_import_group("乙").is_empty(),
                    "recreating a deleted group captured an older import"
                );
                app.video.import_active = false;
                app.video.import_draft = None;
                app.video.import_recovery = None;

                let first = app.lib.root.join("media/first-part.mp4");
                let second = app.lib.root.join("media/second-part.mp4");
                fs::write(&first, b"first part")?;
                fs::write(&second, b"second part")?;
                let series = bilibili::Series {
                    title: "Resume fixture".into(),
                    base: "https://www.bilibili.com/video/BV1xx411c7mD".into(),
                    requested: 0,
                    current: Some(0),
                    parts: vec![
                        bilibili::Part {
                            number: 1,
                            title: "First".into(),
                            duration: 6.,
                            path: Some(first.clone()),
                        },
                        bilibili::Part {
                            number: 2,
                            title: "Second".into(),
                            duration: 6.,
                            path: None,
                        },
                    ],
                };
                for (index, path) in [(0, &first), (1, &second)] {
                    clarora_gpui::video_source::Origin::from_bilibili_series(&series, index)?
                        .write_sidecar(path)?;
                }
                let mut videos = video_library::Collection::load(&app.lib)?;
                let ids = videos.add_in_group(
                    std::slice::from_ref(&first),
                    Some(&series),
                    "Download target",
                )?;
                videos.select(&ids[0])?;
                videos.save(&app.lib)?;
                app.video.collection = videos;
                app.video.series = Some(series.clone());
                let origin = app.media.session.revision();
                app.handle(Action::Page("stats".into()), window, cx);
                let bookmark = json!({"path":first,"position":3.}).to_string();
                app.lib.set_setting("last_video_position", &bookmark)?;
                let task = app.tasks.foreground.begin(TaskScope::Application)?;
                task.complete(Ok(Outcome::PartVideo {
                    series,
                    index: 1,
                    path: second.clone(),
                    target: None,
                    origin,
                    from_end: false,
                    resume: false,
                    group: "Download target".into(),
                }));
                app.poll_tasks(window, cx);
                let reopened = Library::open(app.lib.root.clone())?;
                let videos = video_library::Collection::load(&reopened)?;
                let active = videos
                    .active()
                    .context("selected series missing after completion")?;
                ensure!(
                    active.path == first
                        && active.series.as_ref().is_some_and(|series| {
                            series.current == Some(0) && series.cached(1) == Some(second)
                        })
                        && reopened.setting("last_video_position")? == bookmark,
                    "late Bilibili completion overwrote the saved P or its position"
                );
                self.record(
                    "background Bilibili completion caches P2 and preserves the P1 bookmark",
                    app,
                )?;

                app.handle(Action::Page("video".into()), window, cx);
                app.video.fullscreen = true;
                let task = app.tasks.foreground.begin(TaskScope::Application)?;
                task.complete(Ok(Outcome::VideoAuthRequired(
                    "https://youtu.be/AUTHFIXTURE".into(),
                    app.media.session.revision(),
                    "Download target".into(),
                    process::VideoSource::YouTube,
                )));
                app.poll_tasks(window, cx);
                ensure!(
                    window.has_active_dialog(cx),
                    "video verification dialog did not open"
                );
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        window.draw(cx).clear(cx);
                        window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx);
                    });
                });
            }
            7 => {
                ensure!(
                    !window.has_active_dialog(cx) && app.video.fullscreen,
                    "escape did not dismiss the YouTube verification dialog in fullscreen"
                );
                self.record(
                    "fullscreen YouTube verification dialog renders and accepts Escape",
                    app,
                )?;
                app.video.fullscreen = false;

                let fixture = SkillFixture::start()?;
                let host = fixture.host.clone();
                self.skill_fixture = Some(fixture);
                app.lib.set_setting(
                    "ai_config",
                    &json!({
                        "engine": "compatible",
                        "base_url": host,
                        "model": "skill-fixture"
                    })
                    .to_string(),
                )?;
                app.chat.history = vec![
                    json!({"role": "user", "content": "reference desk 是什么？"}),
                    json!({"role": "assistant", "content": "reference desk 指图书馆或机构的问询台、服务台。"}),
                ];
                app.learning_skill_generation_start_chat(1, cx)?;
                ensure!(
                    app.tasks.learning_skill.is_running()
                        && !app.tasks.foreground.is_running()
                        && !app.learning_skill_generation.is_open()
                        && app
                            .tasks
                            .skill_notice
                            .as_ref()
                            .is_some_and(|n| n.state == TaskState::Running)
                        && app.subtitle_task_banner(cx).is_some(),
                    "Skill extraction did not move into a non-blocking background lane: skill_running={}, foreground={}, modal_open={}, notice_running={}",
                    app.tasks.learning_skill.is_running(),
                    app.tasks.foreground.is_running(),
                    app.learning_skill_generation.is_open(),
                    app.tasks
                        .skill_notice
                        .as_ref()
                        .is_some_and(|n| n.state == TaskState::Running),
                );
                // Long-answer validation errors must not overwrite the running
                // extraction mode while it is in flight.
                let long_answer =
                    "x".repeat(clarora_gpui::learning_skill_extract::MAX_INPUT_CHARS + 1);
                app.chat.history = vec![
                    json!({"role": "user", "content": "解释 reference desk"}),
                    json!({"role": "assistant", "content": long_answer}),
                ];
                let rejected = app.learning_skill_generation_start_chat(1, cx);
                ensure!(
                    rejected.is_err()
                        && app.tasks.learning_skill.is_running()
                        && !app.tasks.foreground.is_running()
                        && !app.learning_skill_generation.is_open()
                        && app
                            .tasks
                            .skill_notice
                            .as_ref()
                            .is_some_and(|n| n.state == TaskState::Running),
                    "concurrent long-answer StartChat corrupted the running background extraction"
                );
                app.learning_skill_generation_start_materials(cx);
                ensure!(
                    app.learning_skill_generation.is_open()
                        && app.tasks.learning_skill.is_running()
                        && !app.tasks.foreground.is_running(),
                    "StartMaterials during background extraction did not reopen progress without cancelling it"
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::CloseGeneration),
                    window,
                    cx,
                );
                ensure!(
                    !app.learning_skill_generation.is_open()
                        && app.tasks.learning_skill.is_running(),
                    "closing the background extraction progress dialog cancelled the task"
                );
                app.handle(Action::Page("stats".into()), window, cx);
                let study = app.tasks.foreground.begin(TaskScope::Material)?;
                study.complete(Ok(Outcome::Output("study still works".into())));
                app.poll_tasks(window, cx);
                ensure!(
                    !app.tasks.foreground.is_running()
                        && app.tasks.learning_skill.is_running()
                        && app.page == "stats"
                        && !app.learning_skill_generation.is_open(),
                    "background Skill extraction blocked studying or foreground work"
                );
                self.record(
                    "background Skill extraction leaves navigation, foreground tasks and study usable",
                    app,
                )?;
                self.record(
                    "concurrent long-answer extraction request keeps background state",
                    app,
                )?;
            }
            8 => {
                let Some(fixture) = self.skill_fixture.as_ref() else {
                    anyhow::bail!("skill fixture missing");
                };
                ensure!(
                    app.tasks.learning_skill.is_running()
                        && !app.tasks.foreground.is_running()
                        && !app.learning_skill_generation.is_open()
                        && app
                            .tasks
                            .skill_notice
                            .as_ref()
                            .is_some_and(|n| n.state == TaskState::Running)
                        && app.subtitle_task_banner(cx).is_some(),
                    "background Skill extraction lost its running notice or blocking state"
                );
                if !fixture.arrived() {
                    return Ok(false);
                }
                fixture.release();
                self.record(
                    "background Skill extraction reaches the model while keeping the modal hidden",
                    app,
                )?;
            }
            9 => {
                app.poll_tasks(window, cx);
                if app.tasks.learning_skill.is_running() {
                    return Ok(false);
                }
                ensure!(
                    !app.tasks.foreground.is_running()
                        && !app.learning_skill_generation.is_open()
                        && app
                            .tasks
                            .skill_notice
                            .as_ref()
                            .is_some_and(|n| { n.state == TaskState::Succeeded && !n.active() })
                        && app.learning_skill_generation.has_pending_drafts()
                        && app
                            .learning_skill_generation
                            .reopen_notice_label(app.ui_lang)
                            .is_some()
                        && app.subtitle_task_banner(cx).is_some(),
                    "completed background Skill extraction did not offer drafts in the task notice: notice_detail={:?}, modal_open={}, pending={}, status={:?}",
                    app.tasks.skill_notice.as_ref().map(|n| n.detail.clone()),
                    app.learning_skill_generation.is_open(),
                    app.learning_skill_generation.has_pending_drafts(),
                    app.status,
                );
                self.record(
                    "completed background Skill extraction surfaces drafts without stealing the current page",
                    app,
                )?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OpenDraftPreview),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skill_generation.is_open()
                        && app.learning_skill_generation.has_pending_drafts(),
                    "opening background Skill drafts did not show the preview"
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::ConfirmAllGeneration),
                    window,
                    cx,
                );
                ensure!(
                    !app.learning_skill_generation.is_open()
                        && app.tasks.skill_notice.is_none()
                        && app.learning_skills.book.skills().iter().any(|skill| {
                            skill.title == "reference desk"
                                && skill.summary == "图书馆或机构的问询台、服务台。"
                                && skill.examples.len() == 3
                                && skill.patterns == ["reference desk"]
                        }),
                    "background Skill drafts could not be confirmed and saved: notice={:?}, open={}, status={:?}",
                    app.tasks.skill_notice.as_ref().map(|n| n.detail.clone()),
                    app.learning_skill_generation.is_open(),
                    app.status,
                );
                self.record(
                    "reopened background Skill drafts can be confirmed and saved",
                    app,
                )?;
            }
            10 => {
                self.install_skill_fixture(app)?;
                app.chat.history = vec![
                    json!({"role": "user", "content": "reference desk 是什么？"}),
                    json!({"role": "assistant", "content": "reference desk 指图书馆或机构的问询台、服务台。"}),
                ];
                app.learning_skill_generation_start_chat(1, cx)?;
                ensure!(
                    app.tasks.learning_skill.is_running()
                        && !app.tasks.foreground.is_running()
                        && !app.learning_skill_generation.is_open()
                        && app
                            .tasks
                            .skill_notice
                            .as_ref()
                            .is_some_and(|n| n.state == TaskState::Running),
                    "pending-preview fixture did not start a hidden background extraction"
                );
            }
            11 => {
                let Some(fixture) = self.skill_fixture.as_ref() else {
                    anyhow::bail!("skill fixture missing");
                };
                if !fixture.arrived() {
                    return Ok(false);
                }
                fixture.release();
            }
            12 => {
                app.poll_tasks(window, cx);
                if app.tasks.learning_skill.is_running() {
                    return Ok(false);
                }
                ensure!(
                    !app.tasks.foreground.is_running()
                        && !app.learning_skill_generation.is_open()
                        && app.learning_skill_generation.has_pending_drafts()
                        && app
                            .tasks
                            .skill_notice
                            .as_ref()
                            .is_some_and(|n| n.state == TaskState::Succeeded && !n.active()),
                    "background preview flow did not finish hidden with pending drafts"
                );
                let before_notice = app
                    .tasks
                    .skill_notice
                    .as_ref()
                    .map(|notice| notice.detail.clone());
                let long_answer =
                    "x".repeat(clarora_gpui::learning_skill_extract::MAX_INPUT_CHARS + 1);
                app.chat.history = vec![
                    json!({"role": "user", "content": "解释 reference desk"}),
                    json!({"role": "assistant", "content": long_answer}),
                ];
                let rejected = app.learning_skill_generation_start_chat(1, cx);
                ensure!(
                    rejected.is_err()
                        && app.learning_skill_generation.has_pending_drafts()
                        && app.learning_skill_generation.is_open()
                        && app
                            .tasks
                            .skill_notice
                            .as_ref()
                            .is_some_and(|n| n.state == TaskState::Succeeded
                                && !n.active()
                                && Some(n.detail.as_str()) == before_notice.as_deref())
                        && app
                            .learning_skill_generation
                            .reopen_notice_label(app.ui_lang)
                            .is_some(),
                    "pending Skill drafts were lost or hidden after long StartChat: open={}, pending={}, notice={:?}",
                    app.learning_skill_generation.is_open(),
                    app.learning_skill_generation.has_pending_drafts(),
                    before_notice,
                );
                self.record("pending Skill drafts survive a long StartChat request", app)?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::CloseGeneration),
                    window,
                    cx,
                );
                ensure!(
                    !app.learning_skill_generation.is_open()
                        && !app.learning_skill_generation.has_pending_drafts()
                        && app.tasks.skill_notice.is_none(),
                    "closing the remaining preview did not clear its pending state"
                );

                let max_chars = clarora_gpui::learning_skill_extract::MAX_INPUT_CHARS.to_string();
                let rejected = app.learning_skill_generation_start_chat(1, cx);
                let materials_label = app.ui_lang.text("查看资料", "Ver materiales");
                ensure!(
                    rejected.is_err()
                        && app.learning_skill_generation.is_open()
                        && !app.learning_skill_generation.has_pending_drafts()
                        && app.learning_skill_generation.pending_sources_selection()
                            == Some((1, 1))
                        && app
                            .learning_skill_generation
                            .reopen_notice_label(app.ui_lang)
                            == Some(materials_label)
                        && app.tasks.skill_notice.is_none()
                        && app.status.contains(max_chars.as_str()),
                    "idle long StartChat did not open a visible Sources validation error: open={}, status={:?}",
                    app.learning_skill_generation.is_open(),
                    app.status,
                );
                self.record(
                    "idle long StartChat opens visible source selection with validation error",
                    app,
                )?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::CloseGeneration),
                    window,
                    cx,
                );
                ensure!(
                    !app.learning_skill_generation.is_open()
                        && app
                            .learning_skill_generation
                            .pending_sources_selection()
                            .is_none()
                        && app.tasks.skill_notice.is_none(),
                    "closing the idle validation Sources modal left it open or kept state"
                );
            }
            13 => {
                self.install_skill_fixture(app)?;
                app.chat.history = vec![
                    json!({"role": "user", "content": "reference desk 是什么？"}),
                    json!({"role": "assistant", "content": "reference desk 指图书馆或机构的问询台、服务台。"}),
                ];
                app.learning_skill_generation_start_chat(1, cx)?;
                ensure!(
                    app.tasks.learning_skill.is_running()
                        && !app.learning_skill_generation.is_open()
                        && app
                            .tasks
                            .skill_notice
                            .as_ref()
                            .is_some_and(|n| n.state == TaskState::Running),
                    "dismissal fixture did not start a running background extraction"
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::DismissBackground),
                    window,
                    cx,
                );
                ensure!(
                    app.tasks.learning_skill.is_running()
                        && app
                            .tasks
                            .skill_notice
                            .as_ref()
                            .is_some_and(|n| n.state == TaskState::Running)
                        && !app.learning_skill_generation.is_open(),
                    "DismissBackground closed or dismissed a still-running Skill extraction"
                );
            }
            14 => {
                let Some(fixture) = self.skill_fixture.as_ref() else {
                    anyhow::bail!("skill fixture missing");
                };
                if !fixture.arrived() {
                    return Ok(false);
                }
                fixture.release();
            }
            15 => {
                app.poll_tasks(window, cx);
                if app.tasks.learning_skill.is_running() {
                    return Ok(false);
                }
                ensure!(
                    !app.learning_skill_generation.is_open()
                        && app.learning_skill_generation.has_pending_drafts()
                        && app
                            .tasks
                            .skill_notice
                            .as_ref()
                            .is_some_and(|n| n.state == TaskState::Succeeded && !n.active()),
                    "background preview for dismissal did not finish hidden with pending drafts"
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::DismissBackground),
                    window,
                    cx,
                );
                ensure!(
                    app.tasks.skill_notice.is_none()
                        && !app.learning_skill_generation.is_open()
                        && !app.learning_skill_generation.has_pending_drafts()
                        && app
                            .learning_skill_generation
                            .reopen_notice_label(app.ui_lang)
                            .is_none(),
                    "DismissBackground did not clear completed hidden Skill drafts and notice: notice={:?}, pending={}, open={}",
                    app.tasks.skill_notice.as_ref().map(|n| n.detail.clone()),
                    app.learning_skill_generation.has_pending_drafts(),
                    app.learning_skill_generation.is_open(),
                );
                self.record(
                    "DismissBackground clears hidden completed Skill drafts and notice",
                    app,
                )?;
            }
            16 => {
                self.install_skill_fixture(app)?;
                app.chat.history = vec![
                    json!({"role": "user", "content": "reference desk 是什么？"}),
                    json!({"role": "assistant", "content": "reference desk 指图书馆或机构的问询台、服务台。"}),
                ];
                app.learning_skill_generation_start_chat(1, cx)?;
                ensure!(
                    app.tasks.learning_skill.is_running()
                        && !app.tasks.foreground.is_running()
                        && !app.learning_skill_generation.is_open()
                        && app
                            .tasks
                            .skill_notice
                            .as_ref()
                            .is_some_and(|n| n.state == TaskState::Running),
                    "cancellation fixture did not start a hidden background extraction"
                );
            }
            17 => {
                let arrived = self
                    .skill_fixture
                    .as_ref()
                    .is_some_and(|fixture| fixture.arrived());
                if !arrived {
                    return Ok(false);
                }
                let foreground = app.tasks.foreground.begin(TaskScope::Application)?;
                let foreground_id = app.tasks.foreground.current_id();
                app.handle(
                    Action::Skill(crate::domains::skills::Command::CancelBackground),
                    window,
                    cx,
                );
                ensure!(
                    app.tasks.learning_skill.is_running()
                        && app
                            .tasks
                            .skill_notice
                            .as_ref()
                            .is_some_and(|n| n.state == TaskState::Cancelling)
                        && app.tasks.foreground.is_running()
                        && app.tasks.foreground.current_id() == foreground_id,
                    "CancelBackground did not mark cancellation or disturbed the foreground task"
                );
                foreground.complete(Ok(Outcome::Output("foreground survived cancel".into())));
                app.poll_tasks(window, cx);
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "foreground task did not complete while background Skill extraction cancelled"
                );
                if let Some(fixture) = self.skill_fixture.as_ref() {
                    fixture.release();
                }
            }
            18 => {
                app.poll_tasks(window, cx);
                if app.tasks.learning_skill.is_running() {
                    return Ok(false);
                }
                let materials_label = app.ui_lang.text("查看资料", "Ver materiales");
                let cancel_message = app.ui_lang.text(
                    "已取消提炼，已保留所选资料。",
                    "Extracción cancelada. Se mantiene la selección.",
                );
                ensure!(
                    !app.tasks.foreground.is_running()
                        && !app.learning_skill_generation.is_open()
                        && !app.learning_skill_generation.has_pending_drafts()
                        && app.learning_skill_generation.pending_sources_selection()
                            == Some((1, 1))
                        && app
                            .learning_skill_generation
                            .reopen_notice_label(app.ui_lang)
                            == Some(materials_label)
                        && app.tasks.skill_notice.as_ref().is_some_and(|n| {
                            n.state == TaskState::Cancelled
                                && !n.active()
                                && n.detail == cancel_message
                        })
                        && app.status == cancel_message,
                    "CancelBackground did not preserve sources/selection or surface Cancelled source notice: open={}, selection={:?}, reopen={:?}, notice={:?}, status={:?}",
                    app.learning_skill_generation.is_open(),
                    app.learning_skill_generation.pending_sources_selection(),
                    app.learning_skill_generation
                        .reopen_notice_label(app.ui_lang),
                    app.tasks.skill_notice.as_ref().map(|n| n.detail.clone()),
                    app.status,
                );
                self.record(
                    "CancelBackground preserves sources and foreground work with source retrieval notice",
                    app,
                )?;
                app.handle(
                    Action::Skill(crate::domains::skills::Command::DismissBackground),
                    window,
                    cx,
                );
                ensure!(
                    app.tasks.skill_notice.is_none()
                        && !app.learning_skill_generation.is_open()
                        && app
                            .learning_skill_generation
                            .reopen_notice_label(app.ui_lang)
                            .is_none()
                        && app
                            .learning_skill_generation
                            .pending_sources_selection()
                            .is_none(),
                    "DismissBackground did not clear hidden cancelled Skill sources and notice"
                );
                self.record(
                    "DismissBackground clears hidden cancelled Skill sources and notice",
                    app,
                )?;
            }
            19 => {
                if let Some(mut fixture) = self.skill_fixture.take() {
                    fixture.stop();
                }
                let custom_constraints = "CUSTOM-SKILL-CONSTRAINT-MARKER：优先记录常用固定搭配。";
                ensure!(
                    app.value(crate::InputKey::SkillPromptConstraints, cx)
                        == clarora_gpui::learning_skill_extract::DEFAULT_CONSTRAINTS,
                    "Skill constraints input did not initialize with defaults: {:?}",
                    app.value(crate::InputKey::SkillPromptConstraints, cx)
                );
                app.set(
                    crate::InputKey::SkillPromptConstraints,
                    custom_constraints.to_string(),
                    window,
                    cx,
                );
                app.handle(Action::SaveSkillPromptConstraints, window, cx);
                ensure!(
                    app.value(crate::InputKey::SkillPromptConstraints, cx) == custom_constraints
                        && clarora_gpui::learning_skill_extract::load_constraints(&app.lib)
                            == custom_constraints
                        && clarora_gpui::learning_skill_extract::load_constraints(&Library::open(
                            app.lib.root.clone()
                        )?) == custom_constraints,
                    "custom Skill constraints were not saved or did not persist: input={:?} stored={:?}",
                    app.value(crate::InputKey::SkillPromptConstraints, cx),
                    clarora_gpui::learning_skill_extract::load_constraints(&app.lib)
                );
                let long_summary =
                    "reference desk 是图书馆或机构里供读者咨询、查找资料和办理借还手续的服务台，通常有工作人员值守。"
                        .repeat(12);
                let overlong_example =
                    "This intentionally overlong example sentence must be skipped by the safety limit check. ".repeat(4);
                let verbose = json!([{
                    "title": "reference desk",
                    "summary": long_summary,
                    "examples": [
                        overlong_example,
                        "The reference desk can help you find books and answer questions.",
                        "Please return this library form to the reference desk today.",
                        "The reference desk staff can help you locate the right book.",
                        "Extra example four should be trimmed.",
                        "Extra example five should be trimmed.",
                        "Extra example six should be trimmed.",
                        "Extra example seven should be trimmed.",
                        "Extra example eight should be trimmed.",
                        "Extra example nine should be trimmed.",
                    ],
                    "patterns": [
                        "reference desk",
                        "at the reference desk",
                        "the reference desk",
                        "contact the reference desk",
                        "service desk",
                        "front desk",
                        "ask the desk",
                        "desk staff",
                        "library desk",
                        "main desk",
                    ],
                    "sources": [1]
                }]);
                let fixture = SkillFixture::start_with(verbose)?;
                let host = fixture.host.clone();
                self.skill_fixture = Some(fixture);
                app.lib.set_setting(
                    "ai_config",
                    &json!({
                        "engine": "compatible",
                        "base_url": host,
                        "model": "skill-fixture"
                    })
                    .to_string(),
                )?;
                app.chat.history = vec![
                    json!({"role": "user", "content": "reference desk 是什么？"}),
                    json!({"role": "assistant", "content": "reference desk 指图书馆或机构的问询台、服务台。"}),
                ];
                app.learning_skill_generation_start_chat(1, cx)?;
                ensure!(
                    app.tasks.learning_skill.is_running()
                        && !app.tasks.foreground.is_running()
                        && !app.learning_skill_generation.is_open()
                        && app
                            .tasks
                            .skill_notice
                            .as_ref()
                            .is_some_and(|n| n.state == TaskState::Running),
                    "verbose Skill fixture did not start a hidden background extraction"
                );
            }
            20 => {
                let Some(fixture) = self.skill_fixture.as_ref() else {
                    anyhow::bail!("verbose skill fixture missing");
                };
                if !fixture.arrived() {
                    return Ok(false);
                }
                fixture.release();
            }
            21 => {
                app.poll_tasks(window, cx);
                if app.tasks.learning_skill.is_running() {
                    return Ok(false);
                }
                ensure!(
                    !app.learning_skill_generation.is_open()
                        && app.learning_skill_generation.has_pending_drafts()
                        && app
                            .tasks
                            .skill_notice
                            .as_ref()
                            .is_some_and(|n| n.state == TaskState::Succeeded && !n.active()),
                    "verbose Skill extraction did not finish with drafts: status={:?}, notice={:?}",
                    app.status,
                    app.tasks.skill_notice.as_ref().map(|n| n.detail.clone())
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::OpenDraftPreview),
                    window,
                    cx,
                );
                ensure!(
                    app.learning_skill_generation.is_open()
                        && app.learning_skill_generation.has_pending_drafts(),
                    "opening verbose Skill drafts did not show preview: status={:?}",
                    app.status
                );
                app.handle(
                    Action::Skill(crate::domains::skills::Command::ConfirmAllGeneration),
                    window,
                    cx,
                );
                let skill = app
                    .learning_skills
                    .book
                    .skills()
                    .iter()
                    .find(|skill| skill.title == "reference desk")
                    .context("compact generated Skill was not saved")?;
                let limits = (
                    clarora_gpui::learning_skill_extract::MAX_SUMMARY_CHARS,
                    clarora_gpui::learning_skill_extract::MAX_EXAMPLES,
                    clarora_gpui::learning_skill_extract::MAX_PATTERNS,
                    clarora_gpui::learning_skill_extract::MAX_SKILL_CHARS,
                );
                let compact_chars =
                    clarora_gpui::learning_skill_extract::skill_content_chars(skill);
                ensure!(
                    skill.summary.chars().count() <= limits.0
                        && skill.examples.len() == limits.1
                        && skill.examples.iter().all(|example| {
                            example.chars().count()
                                <= clarora_gpui::learning_skill_extract::MAX_EXAMPLE_CHARS
                        })
                        && skill.patterns.len() == limits.2
                        && skill.patterns.iter().all(|pattern| {
                            pattern.chars().count()
                                <= clarora_gpui::learning_skill_extract::MAX_PATTERN_CHARS
                        })
                        && compact_chars <= limits.3,
                    "verbose Skill was not compacted within limits {:?}: summary_chars={}, examples={:?}, patterns={:?}, content_chars={compact_chars}",
                    limits,
                    skill.summary.chars().count(),
                    skill.examples,
                    skill.patterns,
                );
                self.record(
                    "verbose Skill extraction compacts summary, examples and patterns within concise limits",
                    app,
                )?;
                ensure!(
                    self.skill_fixture.as_ref().is_some_and(
                        |fixture| fixture.request_contains("CUSTOM-SKILL-CONSTRAINT-MARKER")
                    ),
                    "custom Skill constraints did not reach the model request"
                );
                app.handle(Action::ResetSkillPromptConstraints, window, cx);
                ensure!(
                    clarora_gpui::learning_skill_extract::load_constraints(&app.lib)
                        == clarora_gpui::learning_skill_extract::DEFAULT_CONSTRAINTS
                        && app.value(crate::InputKey::SkillPromptConstraints, cx)
                            == clarora_gpui::learning_skill_extract::DEFAULT_CONSTRAINTS,
                    "reset did not restore default Skill constraints: input={:?} stored={:?}",
                    app.value(crate::InputKey::SkillPromptConstraints, cx),
                    clarora_gpui::learning_skill_extract::load_constraints(&app.lib)
                );
                self.record(
                    "custom Skill generation constraints persist, reach the model request and reset to defaults",
                    app,
                )?;
                if let Some(mut fixture) = self.skill_fixture.take() {
                    fixture.stop();
                }
                self.report(Some(true), None)?;
                return Ok(true);
            }
            _ => anyhow::bail!("unexpected task stage"),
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
        self.check(app, window, cx)
    }
    fn failed(&mut self, error: String) -> Result<()> {
        self.report(Some(false), Some(error))
    }
    fn cleanup(&mut self, app: &mut AppView, _window: &mut Window, _cx: &mut Context<AppView>) {
        app.tasks.foreground.cancel();
        app.tasks.learning_skill.cancel();
        if let Some(fixture) = self.skill_fixture.as_mut() {
            fixture.stop();
        }
        if let Some(request) = &self.request {
            app.chat.finish_request(request);
        }
    }
}
