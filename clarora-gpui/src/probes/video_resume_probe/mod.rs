//! Actual AppView navigation with isolated SQLite and real libmpv decoding.
//! Failure scenarios were recorded before implementation in the task artifacts.
mod phase_1;
mod phase_2;
mod phase_3;
mod phase_4;
use crate::*;

const POSITION: f64 = 6.4;
fn video(lib: &Library) -> PathBuf {
    lib.root.join("media").join("resume-video.mp4")
}
fn other_video(lib: &Library) -> PathBuf {
    lib.root.join("media").join("resume-other.mp4")
}
fn series_b_video(lib: &Library) -> PathBuf {
    lib.root.join("media").join("resume-series-b.mp4")
}
fn transcript_video(lib: &Library) -> PathBuf {
    lib.root.join("media").join("resume-transcript.mp4")
}
fn fresh_download_video(lib: &Library) -> PathBuf {
    lib.root.join("media").join("fresh-no-subtitle.mp4")
}

pub(crate) fn prepare(lib: &Library) -> Result<()> {
    let path = video(lib);
    process::run(
        &process::tool("ffmpeg")?,
        &[
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=15",
            "-t",
            "12",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-an",
            "-y",
        ]
        .into_iter()
        .map(String::from)
        .chain([path.to_string_lossy().into_owned()])
        .collect::<Vec<_>>(),
        &process::cancel_token(),
        Duration::from_secs(30),
    )?;
    fs::copy(&path, other_video(lib))?;
    fs::copy(&path, series_b_video(lib))?;
    fs::copy(&path, transcript_video(lib))?;
    let mut collection = video_library::Collection::load(lib)?;
    let ids = collection.add(std::slice::from_ref(&path), None)?;
    collection.select(&ids[0])?;
    collection.save(lib)?;
    video_subtitles::save(
        lib,
        &path,
        &[
            Cue {
                track: None,
                start: 0.,
                end: 4.,
                text: "Before resume.".into(),
            },
            Cue {
                track: None,
                start: 4.,
                end: 8.,
                text: "Resume this sentence.".into(),
            },
            Cue {
                track: None,
                start: 8.,
                end: 12.,
                text: "After resume.".into(),
            },
        ],
        &process::cancel_token(),
    )?;
    let second_srt = video_subtitles::save(
        lib,
        &other_video(lib),
        &[
            Cue {
                track: None,
                start: 0.3,
                end: 0.34,
                text: "First valid cue".into(),
            },
            Cue {
                track: None,
                start: 1.2,
                end: 1.24,
                text: "Last cue".into(),
            },
        ],
        &process::cancel_token(),
    )?;
    lib.set_setting("inherit_fixture_subtitle", &second_srt)?;
    Ok(())
}

pub(crate) struct Probe {
    out: PathBuf,
    stage: usize,
    entered: Instant,
    cases: Vec<Value>,
    assistant_before_keyboard: Option<(bool, bool, bool, String)>,
    keyboard_position: f64,
    seek_before: f64,
    timeline_request: u64,
    fullscreen_edit_stage: u8,
    fullscreen_edit_started: Instant,
    frozen_transcript: Option<String>,
    reanchor_text: Option<String>,
    blind_repeat_started: bool,
}
impl Probe {
    pub(crate) fn new(out: &Path) -> Self {
        Self {
            out: out.into(),
            stage: 0,
            entered: Instant::now(),
            cases: vec![],
            assistant_before_keyboard: None,
            keyboard_position: 0.,
            seek_before: 0.,
            timeline_request: 0,
            fullscreen_edit_stage: 0,
            fullscreen_edit_started: Instant::now(),
            frozen_transcript: None,
            reanchor_text: None,
            blind_repeat_started: false,
        }
    }
    fn series(
        title: &str,
        base: &str,
        path: &Path,
        count: usize,
        prefix: &str,
    ) -> bilibili::Series {
        let series = bilibili::Series {
            title: title.into(),
            base: base.into(),
            requested: 0,
            current: Some(0),
            parts: (0..count)
                .map(|index| bilibili::Part {
                    number: index as u32 + 1,
                    title: format!("{prefix}{}", index + 1),
                    duration: 12.,
                    path: (index == 0).then(|| path.to_path_buf()),
                })
                .collect(),
        };
        if path.is_file()
            && let Ok(origin) = clarora_gpui::video_source::Origin::from_bilibili_series(&series, 0)
        {
            let _ = origin.write_sidecar(path);
        }
        series
    }
    fn parts_key(app: &AppView, series: &bilibili::Series) -> String {
        clarora_gpui::video_model::parts_key_for_series_lib(&app.lib, &app.video.collection, series)
            .ok()
            .flatten()
            .unwrap_or_else(|| video_progress::series_key(series))
    }
    fn saved_parts_anchor(
        app: &AppView,
        series: &bilibili::Series,
    ) -> Option<video_progress::PartsAnchor> {
        video_progress::Progress::load(&app.lib).parts_anchor(&Self::parts_key(app, series))
    }
    fn parts_ready(app: &mut AppView, window: &Window, cx: &mut Context<AppView>) -> bool {
        if app.video.tab != 1 {
            // Cue loading resets the panel to the subtitle tab; open the part
            // panel again before checking its restored offset.
            app.video.tab = 1;
            cx.notify();
            Self::draw(app, window, cx);
            return false;
        }
        if app.video.parts_scroll.0.borrow().last_item_size.is_none() {
            Self::draw(app, window, cx);
            return false;
        }
        true
    }
    fn advance(&mut self) {
        self.stage += 1;
        self.entered = Instant::now();
    }
    fn record(&mut self, app: &AppView, name: &str) -> Result<()> {
        let state = app.media.player.snapshot();
        self.cases.push(json!({"case":name,"passed":true,"path":state.path,"position":state.position,"duration":state.duration,"paused":state.paused,"error":state.error,"page":app.page,"bookmark":app.lib.setting("last_video_position")?,"part_confirmation":app.video.part_confirmation.is_some(),"series_current":app.video.series.as_ref().and_then(|s| s.current),"triple_sentence":app.media.session.video_sentence().filter(|s| s.total.is_some()).map(|s| s.index),"repeat_three":app.video.sentence_repeat.is_some(),"sentence_repeat":state.sentence_repeat.as_ref().map(|r|json!({"request":r.request_id,"current":r.current_play,"total":r.total_plays,"finished":r.finished,"start":r.start,"end":r.end})),"sentence_range":app.media.session.video_sentence().map(|session|json!({"index":session.index,"start":session.range.0,"end":session.range.1,"total":session.total})),"pending_video_start":app.video.pending_start.as_ref().map(|p|json!({"path":p.path,"paused":p.paused,"from_end":p.from_end,"selected_time":p.selected_time}))}));
        self.report(None, None)
    }
    fn report(&self, passed: Option<bool>, error: Option<String>) -> Result<()> {
        fs::write(
            self.out.join("video-resume-report.json"),
            serde_json::to_vec_pretty(
                &json!({"passed":passed,"error":error,"stage":self.stage,"cases":self.cases,"actual_appview_handlers":true,"actual_libmpv":true,"audio_device":"null","mouse_keyboard_visual_verified":false,"independent_review":false}),
            )?,
        )?;
        Ok(())
    }
    fn at(app: &AppView, path: &Path, position: f64) -> bool {
        let state = app.media.player.snapshot();
        state.path == path.to_string_lossy()
            && state.duration > 11.9
            && state.paused
            && state.error.is_empty()
            && state.frame.is_some()
            && (state.position - position).abs() < 0.18
    }
    fn at_part(app: &AppView, path: &Path) -> bool {
        let state = app.media.player.snapshot();
        state.path == path.to_string_lossy() && state.duration > 11.9 && state.error.is_empty()
    }
    fn stable(&self) -> bool {
        self.entered.elapsed() >= Duration::from_millis(500)
    }
    pub(crate) fn step(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        let result = self.check(app, window, cx);
        if let Err(error) = &result {
            let _ = self.report(Some(false), Some(format!("{error:#}")));
        }
        result
    }
    fn check(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        let stage_timeout = if self.stage == 98 { 25 } else { 8 };
        let snap = app.media.player.snapshot();
        ensure!(
            self.stage == 0 || self.entered.elapsed() < Duration::from_secs(stage_timeout),
            "视频恢复阶段{}超时，实际位置={}，错误={}，path={}，paused={}，dur={}，frame={}，cues={}",
            self.stage,
            snap.position,
            snap.error,
            snap.path,
            snap.paused,
            snap.duration,
            snap.frame.is_some(),
            app.video.cues.len()
        );
        let path = video(&app.lib);
        if app.page == "video" {
            // Hidden windows do not receive normal layout paints. Explicitly
            // request real decoded frames while checking navigation handlers.
            app.media.player.set_video_target(320, 180, true);
        }
        match self.stage {
            0..=33 | 200 | 201 => self.step_phase_1(app, window, cx, path),
            34..=70 => self.step_phase_2(app, window, cx, path),
            71..=106 => self.step_phase_3(app, window, cx, path),
            107..=143 => self.step_phase_4(app, window, cx, path),
            _ => Ok(true),
        }
    }
    fn clicked_cue_playing(app: &AppView, path: &Path, index: usize, three: bool) -> bool {
        let state = app.media.player.snapshot();
        let Some(session) = app.media.session.video_sentence() else {
            return false;
        };
        state.path == path.to_string_lossy()
            && !state.paused
            && state.error.is_empty()
            && app.video.sentence_repeat.is_some() == three
            && session.total.is_some() == three
            && session.index == index
            && state.position >= session.range.0 - 0.05
            && state.position < session.range.0 + 1.
            && state.sentence_repeat.as_ref().is_some_and(|repeat| {
                repeat.request_id == session.request_id
                    && repeat.total_plays == if three { Some(3) } else { None }
                    && repeat.current_play == 1
                    && !repeat.finished
                    && (repeat.start - session.range.0).abs() < 0.001
                    && (repeat.end - session.range.1).abs() < 0.001
            })
    }
    fn paused_middle_repeat(app: &AppView, path: &std::path::Path) -> bool {
        Self::paused_repeat_at(app, path, 4.)
    }
    fn paused_repeat_at(app: &AppView, path: &std::path::Path, expected: f64) -> bool {
        let state = app.media.player.snapshot();
        state.path == path.to_string_lossy()
            && state.paused
            && (state.position - expected).abs() < 0.18
            && app.video.sentence_repeat.is_some()
            && app.media.session.mode == PlaybackMode::Normal
            && app.video.pending_start.is_none()
            && app
                .media
                .session
                .video_sentence()
                .is_some_and(|s| s.total.is_some() && s.index == 1 && padded_range(s, 4., 8.))
            && state.sentence_repeat.as_ref().is_some_and(|s| {
                padded_native(s, 4., 8.)
                    && s.total_plays == Some(3)
                    && s.current_play == 1
                    && app
                        .media
                        .session
                        .video_sentence()
                        .is_some_and(|session| session.request_id == s.request_id)
            })
    }
    fn key(key: &str, is_held: bool) -> KeyDownEvent {
        // Sentence navigation now lives on Shift+arrows; plain arrows seek by
        // two seconds. Existing sentence scenarios use this helper.
        let chord = if matches!(key, "left" | "right") {
            format!("shift-{key}")
        } else {
            key.to_owned()
        };
        let os = if cfg!(target_os = "macos") {
            gpui::OperatingSystem::Mac
        } else if cfg!(target_os = "windows") {
            gpui::OperatingSystem::Windows
        } else {
            gpui::OperatingSystem::Linux
        };
        KeyDownEvent {
            keystroke: Keystroke::parse_with_os(&chord, os).expect("probe key"),
            is_held,
            prefer_character_input: false,
        }
    }
    fn plain_key(key: &str, is_held: bool) -> KeyDownEvent {
        let os = if cfg!(target_os = "macos") {
            gpui::OperatingSystem::Mac
        } else if cfg!(target_os = "windows") {
            gpui::OperatingSystem::Windows
        } else {
            gpui::OperatingSystem::Linux
        };
        KeyDownEvent {
            keystroke: Keystroke::parse_with_os(key, os).expect("probe key"),
            is_held,
            prefer_character_input: false,
        }
    }
    fn dispatch_keys(window: &Window, cx: &mut Context<AppView>, keys: &[&str]) {
        let handle = window.window_handle();
        let os = cx.platform_info().os;
        let keys = keys
            .iter()
            .map(|key| {
                let chord = if matches!(*key, "left" | "right") {
                    format!("shift-{key}")
                } else {
                    (*key).to_owned()
                };
                Keystroke::parse_with_os(&chord, os).expect("probe key")
            })
            .collect::<Vec<_>>();
        cx.defer(move |cx| {
            let _ = handle.update(cx, move |_, window, cx| {
                window.draw(cx).clear(cx);
                for key in keys {
                    window.dispatch_keystroke(key, cx);
                }
            });
        });
    }
    fn dispatch_plain_keys(window: &Window, cx: &mut Context<AppView>, keys: &[&str]) {
        let handle = window.window_handle();
        let os = cx.platform_info().os;
        let keys = keys
            .iter()
            .map(|key| Keystroke::parse_with_os(key, os).expect("probe key"))
            .collect::<Vec<_>>();
        cx.defer(move |cx| {
            let _ = handle.update(cx, move |_, window, cx| {
                window.draw(cx).clear(cx);
                for key in keys {
                    window.dispatch_keystroke(key, cx);
                }
            });
        });
    }
    fn draw(app: &mut AppView, window: &Window, cx: &mut Context<AppView>) {
        // Probe stages mutate video state directly rather than through
        // AppView::handle; bust the cached study panel before drawing so hidden
        // layout checks observe the same state as a real UI redraw.
        app.video_study_panel.update(cx, |_panel, cx| cx.notify());
        let handle = window.window_handle();
        cx.defer(move |cx| {
            // The diagnostic may remove the window before this deferred draw
            // runs on failure cleanup.
            let _ = handle.update(cx, |_, window, cx| window.draw(cx).clear(cx));
        });
    }
}

fn padded_range(session: clarora_gpui::video_repeat::Session, start: f64, cue_end: f64) -> bool {
    session.range.0 == start
        && session.range.1 >= cue_end
        && session.range.1 <= cue_end + clarora_gpui::video_repeat::END_PADDING + 0.001
}

fn padded_native(repeat: &clarora_gpui::media::SentenceRepeat, start: f64, cue_end: f64) -> bool {
    repeat.start == start
        && repeat.end >= cue_end
        && repeat.end <= cue_end + clarora_gpui::video_repeat::END_PADDING + 0.001
}
