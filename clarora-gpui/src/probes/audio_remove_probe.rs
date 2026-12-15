//! Actual modal actions and SQLite deletion; not physical pointer input evidence.
use crate::*;
use local_media_ui::{FileChoice, ManageTarget};
use std::{cell::Cell, rc::Rc};
const A: &str = "probe-audio-a";
const B: &str = "probe-audio-b";
const EXTRA: &str = "remove-extra";
const GROUP: &str = "probe-group-a";
pub(crate) fn prepare(out: &Path) -> Result<Library> {
    let lib = ui_controller_probe::prepare(out)?;
    let mut extra = lib
        .list("listening_audios")?
        .into_iter()
        .find(|r| text(r, "id") == A)
        .context("fixture audio")?;
    extra.insert("id".into(), json!(EXTRA));
    extra.insert("name".into(), json!("额外的音频"));
    lib.put("listening_audios", Value::Object(extra))?;
    Ok(lib)
}
pub(crate) struct Probe {
    out: PathBuf,
    start: Instant,
    stage: u8,
    originals: Vec<Row>,
    cases: Vec<Value>,
    video_job_tx: Option<std::sync::mpsc::Sender<video_jobs::Event>>,
}
impl Probe {
    pub fn new(out: &Path) -> Self {
        Self {
            out: out.into(),
            start: Instant::now(),
            stage: 0,
            originals: vec![],
            cases: vec![],
            video_job_tx: None,
        }
    }
    fn file_target(&self) -> Result<ManageTarget> {
        let row = self
            .originals
            .iter()
            .find(|row| text(row, "id") == B)
            .context("audio fixture B")?;
        Ok(ManageTarget::Audio {
            group: text(row, "practice_id"),
            id: B.into(),
        })
    }
    fn key(key: &str, window: &mut Window, cx: &mut Context<AppView>) {
        let stroke =
            Keystroke::parse_with_os(key, cx.platform_info().os).expect("diagnostic keystroke");
        let handle = window.window_handle();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                window.dispatch_keystroke(stroke, cx);
            });
        });
    }
    fn note(&mut self, label: &str) {
        self.cases.push(json!({"case":label,"passed":true}));
    }
    fn restore(&self, app: &mut AppView) -> Result<()> {
        let existing: std::collections::BTreeSet<_> = app
            .lib
            .list("listening_audios")?
            .iter()
            .map(|row| text(row, "id"))
            .collect();
        for row in &self.originals {
            if !existing.contains(&text(row, "id")) {
                app.lib
                    .put("listening_audios", Value::Object(row.clone()))?;
            }
        }
        app.refresh();
        Ok(())
    }
    fn report(&self, passed: bool, error: Option<String>) -> Result<()> {
        fs::write(
            self.out.join("audio-remove-report.json"),
            serde_json::to_vec_pretty(
                &json!({"passed":passed,"stage":self.stage,"error":error,"cases":self.cases,"hidden_native_window":true,"physical_input_verified":false}),
            )?,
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
            self.start.elapsed() < Duration::from_secs(30),
            "audio remove dialog timeout stage {}: {}",
            self.stage,
            app.status
        );
        app.poll_data(window, cx);
        match self.stage {
            0 => {
                self.originals = app.lib.list("listening_audios")?;
                app.handle(Action::Page("library".into()), window, cx);
            }
            1 => {
                if app.audio.audios.len() != 3 || app.audio.practice_id != GROUP {
                    return Ok(false);
                }
                app.handle(Action::LibraryDelete(vec![A.into()]), window, cx);
                ensure!(
                    window.has_active_dialog(cx) && app.audio.library.pending_delete.len() == 1,
                    "single remove did not open modal"
                );
                ensure!(
                    app.lib.list("listening_audios")?.len() == 3,
                    "opening removed record"
                );
                self.note("single audio opens modal without deleting");
            }
            2 => Self::key("escape", window, cx),
            3 => {
                if window.has_active_dialog(cx) {
                    return Ok(false);
                }
                ensure!(
                    app.audio.library.pending_delete.is_empty()
                        && app.lib.list("listening_audios")?.len() == 3,
                    "cancel changed records or retained pending selection"
                );
                self.note("real dialog cancel clears pending state and preserves records");
                app.handle(Action::LibraryDelete(vec![A.into()]), window, cx);
            }
            4 => Self::key("enter", window, cx),
            5 => {
                if window.has_active_dialog(cx) {
                    return Ok(false);
                }
                let rows = app.lib.list("listening_audios")?;
                ensure!(
                    rows.len() == 2 && !rows.iter().any(|r| text(r, "id") == A),
                    "single confirmation did not remove only target"
                );
                self.note("real confirm callback passes modal guard and removes one target");
                self.restore(app)?;
            }
            6 => {
                if app.audio.audios.len() != 3 {
                    return Ok(false);
                }
                app.handle(
                    Action::LibraryDelete(vec![A.into(), EXTRA.into()]),
                    window,
                    cx,
                );
                ensure!(
                    window.has_active_dialog(cx) && app.audio.library.pending_delete.len() == 2,
                    "batch modal"
                );
            }
            7 => Self::key("enter", window, cx),
            8 => {
                if window.has_active_dialog(cx) {
                    return Ok(false);
                }
                let rows = app.lib.list("listening_audios")?;
                ensure!(
                    rows.len() == 1 && text(&rows[0], "id") == B,
                    "batch removed wrong records"
                );
                for row in &self.originals {
                    ensure!(
                        Path::new(&text(row, "audio_uri")).is_file()
                            && Path::new(&text(row, "subtitle_uri")).is_file(),
                        "attachment deleted"
                    );
                }
                self.note(
                    "batch confirm removes selected records only and preserves all attachments",
                );
                self.restore(app)?;
            }
            9 => {
                if app.audio.audios.len() != 3 {
                    return Ok(false);
                }
                app.handle(
                    Action::LibraryDelete(vec![A.into(), EXTRA.into()]),
                    window,
                    cx,
                );
                audio_library::move_records(&app.lib, GROUP, "probe-group-b", &[EXTRA.into()])?;
            }
            10 => Self::key("enter", window, cx),
            11 => {
                ensure!(
                    window.has_active_dialog(cx)
                        && app.audio.library.pending_delete.len() == 2
                        && app.lib.list("listening_audios")?.len() == 3,
                    "changed group did not reject batch atomically"
                );
                self.note("concurrent membership change rejects atomically and keeps modal open");
                Self::key("escape", window, cx);
            }
            12 => {
                if window.has_active_dialog(cx) {
                    return Ok(false);
                }
                app.handle(Action::LibraryConfirmDelete(GROUP.into()), window, cx);
                ensure!(
                    app.lib.list("listening_audios")?.len() == 3
                        && app.audio.library.pending_delete.is_empty(),
                    "unarmed confirmation removed records"
                );
                self.note("confirmation outside modal cannot remove anything");
            }
            13 => {
                let directory = app.lib.root.join("folder-import-dialog");
                fs::create_dir_all(&directory)?;
                app.open_audio_directory_import_dialog(directory, window, cx)?;
                ensure!(
                    window.has_active_dialog(cx),
                    "folder import did not open its name dialog"
                );
                self.note("folder import opens a current/new group dialog before writing");
            }
            14 => Self::key("escape", window, cx),
            15 => {
                if window.has_active_dialog(cx) {
                    return Ok(false);
                }
                ensure!(
                    app.lib.list("listening_audios")?.len() == 3
                        && app
                            .lib
                            .list("listening_practices")?
                            .iter()
                            .any(|row| text(row, "id") == GROUP),
                    "cancelling folder import changed records"
                );
                self.note("cancelling the folder name dialog writes nothing");
                app.handle(Action::LibraryDeleteGroup, window, cx);
                ensure!(
                    window.has_active_dialog(cx),
                    "group delete did not open its dialog"
                );
            }
            16 => Self::key("escape", window, cx),
            17 => {
                if window.has_active_dialog(cx) {
                    return Ok(false);
                }
                ensure!(
                    app.lib.list("listening_audios")?.len() == 3
                        && app
                            .lib
                            .list("listening_practices")?
                            .iter()
                            .any(|row| text(row, "id") == GROUP),
                    "cancelling group delete changed records"
                );
                self.note("cancelling group delete keeps the group and its audio");
                app.handle(Action::LibraryDeleteGroup, window, cx);
            }
            18 => Self::key("enter", window, cx),
            19 => {
                if window.has_active_dialog(cx) {
                    return Ok(false);
                }
                ensure!(
                    !app.lib
                        .list("listening_practices")?
                        .iter()
                        .any(|row| text(row, "id") == GROUP)
                        && !app
                            .lib
                            .list("listening_audios")?
                            .iter()
                            .any(|row| text(row, "practice_id") == GROUP),
                    "confirmed group delete left records"
                );
                for row in self
                    .originals
                    .iter()
                    .filter(|row| text(row, "practice_id") == GROUP)
                {
                    ensure!(
                        Path::new(&text(row, "audio_uri")).is_file()
                            && Path::new(&text(row, "subtitle_uri")).is_file(),
                        "group delete removed attachment files"
                    );
                }
                self.note("confirmed group delete removes records and keeps files");
                app.handle(Action::ManageLocalMedia(self.file_target()?), window, cx);
                ensure!(
                    window.has_active_dialog(cx),
                    "file deletion did not open its dialog"
                );
            }
            20 => Self::key("escape", window, cx),
            21 => {
                if window.has_active_dialog(cx) {
                    return Ok(false);
                }
                let audio = self
                    .originals
                    .iter()
                    .find(|row| text(row, "id") == B)
                    .context("audio fixture B")?;
                ensure!(
                    Path::new(&text(audio, "audio_uri")).is_file(),
                    "cancel deleted the file"
                );
                self.note("cancelling local file deletion keeps the audio");
                app.open_local_media_choices(
                    self.file_target()?,
                    Rc::new(Cell::new(FileChoice::DeleteFile)),
                    window,
                    cx,
                )?;
            }
            22 => Self::key("enter", window, cx),
            23 => {
                if window.has_active_dialog(cx) {
                    return Ok(false);
                }
                let original = self
                    .originals
                    .iter()
                    .find(|row| text(row, "id") == B)
                    .context("audio fixture B")?;
                let rows = app.lib.list("listening_audios")?;
                let kept = rows
                    .iter()
                    .find(|row| text(row, "id") == B)
                    .context("confirmed deletion removed the audio record")?;
                ensure!(
                    original == kept,
                    "confirmed deletion changed the audio record"
                );
                ensure!(
                    !Path::new(&text(kept, "audio_uri")).exists()
                        && Path::new(&text(kept, "subtitle_uri")).is_file(),
                    "confirm did not delete only the selected audio file"
                );
                self.note("native file deletion confirmation removes one audio file and keeps its record and subtitle");
                let audio = PathBuf::from(text(kept, "audio_uri"));
                fs::write(&audio, b"initial file")?;
                app.open_local_media_choices(
                    self.file_target()?,
                    Rc::new(Cell::new(FileChoice::RemoveAndDelete)),
                    window,
                    cx,
                )?;
                fs::write(&audio, b"replacement after opening the confirmation")?;
            }
            24 => Self::key("enter", window, cx),
            25 => {
                ensure!(
                    window.has_active_dialog(cx),
                    "changed file closed combined confirmation"
                );
                let original = self
                    .originals
                    .iter()
                    .find(|row| text(row, "id") == B)
                    .context("audio fixture B")?;
                ensure!(
                    app.lib
                        .list("listening_audios")?
                        .iter()
                        .any(|row| text(row, "id") == B)
                        && Path::new(&text(original, "audio_uri")).is_file(),
                    "failed file deletion did not preserve record"
                );
                self.note(
                    "combined deletion keeps the record if the file changed after the preview",
                );
                Self::key("escape", window, cx);
            }
            26 => {
                if window.has_active_dialog(cx) {
                    return Ok(false);
                }
                app.open_local_media_choices(
                    self.file_target()?,
                    Rc::new(Cell::new(FileChoice::RemoveAndDelete)),
                    window,
                    cx,
                )?;
            }
            27 => Self::key("enter", window, cx),
            28 => {
                if window.has_active_dialog(cx) {
                    return Ok(false);
                }
                let original = self
                    .originals
                    .iter()
                    .find(|row| text(row, "id") == B)
                    .context("audio fixture B")?;
                ensure!(
                    !app.lib
                        .list("listening_audios")?
                        .iter()
                        .any(|row| text(row, "id") == B)
                        && !Path::new(&text(original, "audio_uri")).exists()
                        && Path::new(&text(original, "subtitle_uri")).is_file(),
                    "combined confirmation did not delete exactly the target file and record"
                );
                self.note("one native confirmation removes the selected record and file and keeps its subtitle");
                let path = app.lib.root.join("media/combined-video.mp4");
                fs::write(&path, b"local video fixture")?;
                let mut collection = video_library::Collection::load(&app.lib)?;
                let ids = collection.add(std::slice::from_ref(&path), None)?;
                collection.save(&app.lib)?;
                let subtitle_srt = clarora_gpui::video_subtitles::save(
                    &app.lib,
                    &path,
                    &[clarora_gpui::subtitles::Cue {
                        start: 0.0,
                        end: 2.0,
                        text: "Combined remove subtitle.".into(),
                        track: None,
                    }],
                    &clarora_gpui::process::cancel_token(),
                )?;
                ensure!(
                    Path::new(&subtitle_srt).is_file(),
                    "combined video subtitle fixture was not written"
                );
                app.lib
                    .set_setting("probe_combined_video_srt", &subtitle_srt)?;
                app.video.collection = collection;
                app.video.path = Some(path.clone());
                app.lib.set_setting(
                    "last_video_position",
                    &json!({"path": path, "position": 2.0}).to_string(),
                )?;
                app.open_local_media_choices(
                    ManageTarget::Video(ids[0].clone()),
                    Rc::new(Cell::new(FileChoice::RemoveAndDelete)),
                    window,
                    cx,
                )?;
            }
            29 => Self::key("enter", window, cx),
            30 => {
                if window.has_active_dialog(cx) {
                    return Ok(false);
                }
                let path = app.lib.root.join("media/combined-video.mp4");
                let subtitle_srt = app.lib.setting("probe_combined_video_srt")?;
                let collection = video_library::Collection::load_read_only(&app.lib)?;
                ensure!(
                    !path.exists()
                        && !collection.items.iter().any(|video| video.contains(&path))
                        && !subtitle_srt.is_empty()
                        && !Path::new(&subtitle_srt).exists(),
                    "combined video confirmation left the file, favorite, or default-cleared subtitle cache"
                );
                self.note(
                    "one native confirmation removes the selected video favorite, local file, and default-checked subtitle cache",
                );
                // R-002: Removing a video favorite while its own video_job is running
                // cancels the job and removes the favorite (while keeping file deletion blocked).
                let busy_path = app.lib.root.join("media/busy-video.mp4");
                fs::write(&busy_path, b"busy video fixture")?;
                let mut collection = video_library::Collection::load(&app.lib)?;
                let busy_ids = collection.add(std::slice::from_ref(&busy_path), None)?;
                collection.save(&app.lib)?;
                app.video.collection = collection;
                let cancel_flag = clarora_gpui::process::cancel_token();
                let (tx, events) = std::sync::mpsc::channel();
                self.video_job_tx = Some(tx);
                app.tasks.video_job = Some(video_jobs::Job {
                    mode: video_jobs::Mode::English,
                    translation_target: clarora_gpui::language::TargetLang::Zh,
                    done: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    source_id: busy_ids[0].clone(),
                    cancel: cancel_flag.clone(),
                    events,
                });
                ensure!(
                    app.ensure_media_management_allowed(
                        &ManageTarget::Video(busy_ids[0].clone()),
                        true,
                    )
                    .is_err(),
                    "file deletion was allowed while target video_job is running"
                );
                app.open_local_media_choices(
                    ManageTarget::Video(busy_ids[0].clone()),
                    Rc::new(Cell::new(FileChoice::Remove)),
                    window,
                    cx,
                )?;
                ensure!(
                    window.has_active_dialog(cx),
                    "video remove dialog did not open while target video_job is running"
                );
            }
            31 => {
                ensure!(
                    app.tasks.video_job.is_some(),
                    "target video_job disappeared before confirmation"
                );
                Self::key("enter", window, cx);
            }
            32 => {
                if window.has_active_dialog(cx) {
                    return Ok(false);
                }
                let busy_path = app.lib.root.join("media/busy-video.mp4");
                let cancelled = app
                    .tasks
                    .video_job
                    .as_ref()
                    .is_some_and(|job| job.cancel.load(Ordering::SeqCst));
                app.tasks.video_job = None;
                self.video_job_tx = None;
                let collection = video_library::Collection::load_read_only(&app.lib)?;
                ensure!(
                    cancelled
                        && busy_path.is_file()
                        && !collection.items.iter().any(|v| v.contains(&busy_path)),
                    "removing video during its own video_job did not cancel job or keep file"
                );
                self.note("removing a video favorite during its own video_job cancels the job and preserves the file");

                // R-004: Removing a video favorite while an audio session is active
                // clears video state without interrupting audio playback or shared loop state.
                let audio_session_video = app.lib.root.join("media/audio-session-video.mp4");
                fs::write(&audio_session_video, b"video removed during audio session")?;
                let mut collection = video_library::Collection::load(&app.lib)?;
                let v_ids = collection.add(std::slice::from_ref(&audio_session_video), None)?;
                collection.save(&app.lib)?;
                app.video.collection = collection;
                app.video.path = Some(audio_session_video.clone());
                app.media.session.claim(
                    PlaybackOwner::Audio(A.to_string()),
                    app.lib.root.join("media/active-audio.wav"),
                    PlaybackMode::Ab,
                );
                app.media.session.loop_a = Some(0.5);
                app.media.session.loop_b = Some(1.5);
                app.media.session.end_handled = false;
                app.remove_video_favorite(&v_ids[0], window, cx)?;
                ensure!(
                    app.video.path.is_none()
                        && app.media.session.is_audio(A)
                        && app.media.session.loop_a == Some(0.5)
                        && app.media.session.loop_b == Some(1.5)
                        && app.media.session.mode == PlaybackMode::Ab
                        && !app.media.session.end_handled,
                    "removing a video favorite disrupted an active audio playback session"
                );
                self.note("removing a video favorite preserves active audio playback session and loop state");
                self.report(true, None)?;
                return Ok(true);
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
