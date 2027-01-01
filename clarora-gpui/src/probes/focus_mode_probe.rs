//! Inactive hidden native self-check. Never activates a kiosk on the user's desktop.
// Unified-control failure scenarios, recorded before changing the production UI:
// - The header action and its state label diverge for idle, running, paused or rest.
// - Waiting for the next round still starts automatically or bypasses the shared action.
// - A reopened strict timer silently enables native restrictions instead of offering resume.
// - Removing the duplicate status-bar controls loses the only start/pause/resume path.
// - The single header loses contrast or overflows in dark/fullscreen/narrow layouts.
use crate::*;
use focus_mode_ui::native;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
static LABEL_COLORS: std::sync::OnceLock<Mutex<Vec<Value>>> = std::sync::OnceLock::new();
static CONTROL_BOUNDS: std::sync::OnceLock<Mutex<HashMap<&'static str, Bounds<Pixels>>>> =
    std::sync::OnceLock::new();
fn label_colors() -> Vec<Value> {
    LABEL_COLORS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .clone()
}
fn reset_control_bounds() {
    CONTROL_BOUNDS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .clear();
}
fn control_bounds(name: &str) -> Option<Bounds<Pixels>> {
    CONTROL_BOUNDS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .get(name)
        .copied()
}
pub(crate) fn wrap_control_bounds(
    name: &'static str,
    element: impl IntoElement + 'static,
) -> AnyElement {
    if !std::env::args().any(|arg| arg == "--focus-mode-check")
        || std::env::var("CLARORA_FOCUS_DIAGNOSTIC_INACTIVE").as_deref() != Ok("1")
    {
        return element.into_any_element();
    }
    div()
        .on_children_prepainted(move |children, _, _| {
            if let Some(bounds) = children.first().copied() {
                CONTROL_BOUNDS
                    .get_or_init(Default::default)
                    .lock()
                    .unwrap()
                    .insert(name, bounds);
            }
        })
        .child(element)
        .into_any_element()
}
fn probe_mouse_click(window: &mut Window, cx: &mut App, position: Point<Pixels>) {
    window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }),
        cx,
    );
    window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
        }),
        cx,
    );
}
pub(crate) fn label_color_probe(background: Hsla) -> Option<AnyElement> {
    button_color_probe(background, "computer-focus")
}
pub(crate) fn button_color_probe(background: Hsla, control: &'static str) -> Option<AnyElement> {
    if !std::env::args().any(|arg| arg == "--focus-mode-check")
        || std::env::var("CLARORA_FOCUS_DIAGNOSTIC_INACTIVE").as_deref() != Ok("1")
    {
        return None;
    }
    Some(canvas(|_, _, _| (), move |_, _, window, cx| {
        let foreground: Rgba = window.text_style().color.into();
        let background: Rgba = background.into();
        let luminance = |c: Rgba| {
            let linear = |v: f32| { let v = v as f64; if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } };
            0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
        };
        let a = luminance(foreground);
        let b = luminance(background);
        let row = json!({"control":control,"theme":format!("{:?}",cx.theme().mode),"foreground":[foreground.r,foreground.g,foreground.b,foreground.a],"background":[background.r,background.g,background.b,background.a],"contrast":(a.max(b)+0.05)/(a.min(b)+0.05)});
        let mut values = LABEL_COLORS.get_or_init(Default::default).lock().unwrap();
        if !values.contains(&row) { values.push(row); }
    }).absolute().size_full().into_any_element())
}
type LayoutResult = Arc<Mutex<Option<std::result::Result<Vec<Value>, String>>>>;
struct FocusLayoutView {
    app: Entity<AppView>,
    result: LayoutResult,
}
impl Render for FocusLayoutView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.result.lock().unwrap().is_none() {
            let value = self
                .app
                .update(cx, |app, cx| Probe::measure_bars(app, window, cx));
            *self.result.lock().unwrap() = Some(value.map_err(|error| format!("{error:#}")));
        }
        div().size_full().child(self.app.clone())
    }
}
pub(crate) struct Probe {
    out: PathBuf,
    stage: usize,
    started: Instant,
    feedback_hover_since: Option<Instant>,
    cases: Vec<Value>,
    baseline: usize,
    layouts: LayoutResult,
    original_theme: Option<ThemeMode>,
    /// Keep the pre-measurement Root entity alive. Releasing it after a new
    /// component Root is installed would run its WindowStateHost release
    /// callback and delete the new root's window state for the same window id.
    _retained_root: Option<Entity<Root>>,
}
impl Probe {
    pub fn new(out: &Path) -> Self {
        Self {
            out: out.into(),
            stage: 0,
            started: Instant::now(),
            feedback_hover_since: None,
            cases: vec![],
            baseline: 0,
            layouts: Arc::new(Mutex::new(None)),
            original_theme: None,
            _retained_root: None,
        }
    }
    fn note(&mut self, name: &str, app: &AppView) -> Result<()> {
        ensure!(
            !native::is_active(),
            "diagnostic unexpectedly became active; refusing to restrict desktop"
        );
        self.cases.push(json!({"case":name,"passed":true,"presentation_options":native::options(),"active":app.focus_mode.active(),"goal_seconds":app.timer.goal_seconds(),"elapsed_or_rest_seconds":app.timer_seconds}));
        Ok(())
    }
    fn control(app: &AppView, label: &str) -> Result<()> {
        ensure!(
            app.focus_control_label() == label,
            "unified focus control label: expected {label}, got {}",
            app.focus_control_label()
        );
        ensure!(
            if label == "紧急结束" {
                matches!(app.focus_control_primary_action(), Action::FocusEmergency)
            } else {
                matches!(app.focus_control_primary_action(), Action::TimerPause)
            },
            "unified focus control primary action does not match {label}"
        );
        Ok(())
    }
    fn step(
        &mut self,
        app: &mut AppView,
        w: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        ensure!(
            self.started.elapsed() < Duration::from_secs(30),
            "focus diagnostic timed out at stage {} (position={}, paused={}, sentence={:?}, video_focus={}, status={})",
            self.stage,
            app.media.player.snapshot().position,
            app.media.player.snapshot().paused,
            app.media.session.video_sentence().map(|s| s.index),
            w.focused(cx) == Some(app.focus.clone()),
            app.status
        );
        match self.stage {
            0 => {
                app.timer_chimes = timer_chimes::Chimes::without_audio_device(
                    app.lib.root.join("cache/timer-chimes"),
                );
                ensure!(!native::is_active(), "diagnostic must remain inactive");
                self.original_theme = Some(cx.theme().mode);
                Theme::change(ThemeMode::Light, None, cx);
                design::apply(cx);
                self.baseline = native::options();
                let now = focus_timer::now_ms();

                app.handle(Action::TimerReset, w, cx);
                Self::control(app, "开始专注")?;
                let action = app.focus_control_primary_action();
                app.handle(action, w, cx);
                ensure!(
                    app.timer.is_running() && !app.timer.strict(),
                    "ordinary start enabled restrictions or failed"
                );
                Self::control(app, "暂停专注")?;
                self.note("single header action starts an ordinary focus timer without native restrictions", app)?;
                let action = app.focus_control_primary_action();
                app.handle(action, w, cx);
                ensure!(
                    app.timer.paused() && !app.timer.is_running(),
                    "header pause failed"
                );
                Self::control(app, "继续专注")?;
                let action = app.focus_control_primary_action();
                app.handle(action, w, cx);
                ensure!(
                    app.timer.is_running() && !app.timer.strict(),
                    "header resume failed"
                );
                Self::control(app, "暂停专注")?;
                self.note(
                    "same header action pauses and resumes focus with matching labels",
                    app,
                )?;

                app.lib.set_setting(focus_timer::KEY, &json!({"version":1,"strict":false,"focus":false,"paused":false,"duration_ms":300000,"remaining_ms":300000,"deadline_ms":now+300000}).to_string())?;
                app.timer = focus_timer::Timer::load(&app.lib, now)?.timer;
                app.timer_seconds = app.timer.display_seconds(now);
                Self::control(app, "暂停休息")?;
                let action = app.focus_control_primary_action();
                app.handle(action, w, cx);
                Self::control(app, "继续休息")?;
                let action = app.focus_control_primary_action();
                app.handle(action, w, cx);
                ensure!(
                    app.timer.is_running() && !app.timer.focus(),
                    "header rest resume began focus instead"
                );
                Self::control(app, "暂停休息")?;
                self.note("single header action pauses and resumes rest without starting a new focus round", app)?;

                app.timer.start_strict(&app.lib, now, 60)?;
                app.timer = focus_timer::Timer::load(&app.lib, now)?.timer;
                app.timer_seconds = app.timer.display_seconds(now);
                Self::control(app, "继续专注")?;
                ensure!(
                    !app.focus_mode.active() && native::options() == self.baseline,
                    "reopened strict timer activated native restrictions"
                );
                self.note("reopened strict timer offers explicit computer-focus resume without restricting the desktop", app)?;

                app.lib.set_setting(focus_timer::KEY, &json!({"version":1,"strict":false,"focus":false,"paused":false,"duration_ms":300000,"remaining_ms":300000,"deadline_ms":now-1}).to_string())?;
                app.timer = focus_timer::Timer::load(&app.lib, now)?.timer;
                app.timer_seconds = app.timer.display_seconds(now);
                Self::control(app, "开始下一轮专注")?;
                ensure!(
                    !app.timer.is_running() && !app.focus_mode.active(),
                    "waiting confirmation is not explicit in the timer UI"
                );
                self._retained_root = w.root::<Root>().flatten();
                let handle = w.window_handle();
                let app = cx.entity();
                let result = self.layouts.clone();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, move |_, w, cx| {
                        w.replace_root(cx, |w, cx| {
                            let view = cx.new(|_| FocusLayoutView { app, result });
                            Root::new(view, w, cx)
                        });
                        w.draw(cx).clear(cx);
                    });
                });
                self.stage = 9;
            }
            9 => {
                let layout = self.layouts.lock().unwrap().clone();
                let Some(layout) = layout else {
                    return Ok(false);
                };
                layout.map_err(anyhow::Error::msg)?;
                if !label_colors()
                    .iter()
                    .any(|r| r["control"] == "timer-confirmation" && r["theme"] == "Light")
                {
                    Self::keys(w, cx, &[]);
                    return Ok(false);
                }
                Theme::change(ThemeMode::Dark, None, cx);
                design::apply(cx);
                Self::keys(w, cx, &[]);
                self.stage = 14;
            }
            14 => {
                if !label_colors()
                    .iter()
                    .any(|r| r["control"] == "timer-confirmation" && r["theme"] == "Dark")
                {
                    Self::keys(w, cx, &[]);
                    return Ok(false);
                }
                Theme::change(ThemeMode::Light, None, cx);
                design::apply(cx);
                self.note("single header focus control and display-only timer status lay out in light/dark, normal/fullscreen and narrow/wide widths", app)?;
                let action = app.focus_control_primary_action();
                app.handle(action, w, cx);
                Self::control(app, "暂停专注")?;
                ensure!(
                    app.timer.is_running()
                        && app.timer.focus()
                        && app.timer_seconds == 0
                        && !app.timer.strict()
                        && !app.focus_mode.active(),
                    "actual confirmation action did not begin a full new focus round"
                );
                self.note("rest completion waits for actual AppView confirmation before starting the next focus", app)?;
                app.handle(Action::TimerReset, w, cx);
                Self::control(app, "开始专注")?;
                ensure!(!app.timer.is_running(), "reset did not clear waiting state");
                app.media.player = Player::without_audio_device();
                video_resume_probe::prepare(&app.lib)?;
                app.handle(Action::Page("video".into()), w, cx);
                ensure!(
                    app.open_at(app.lib.root.join("media/resume-video.mp4"), 0., true),
                    "video fixture failed to open"
                );
                self.stage = 3;
            }
            3 => {
                app.media.player.set_video_target(320, 180, true);
                let state = app.media.player.snapshot();
                if state.duration < 11.9 || state.frame.is_none() || app.video.cues.len() != 3 {
                    return Ok(false);
                }
                app.handle(Action::VideoSentenceRepeat(Some(0), Some(3)), w, cx);
                app.media.player.set("pause", "yes");
                self.stage = 8;
            }
            8 => {
                if !app.media.player.snapshot().paused || !Self::at_sentence(app, 0) {
                    return Ok(false);
                }
                if !app.assistant_open {
                    app.handle(Action::Assistant, w, cx);
                }
                app.handle(Action::TimerReset, w, cx);
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.focus(w, cx));
                let ordinary = app.focus_control_primary_action();
                app.handle(ordinary, w, cx);
                ensure!(
                    app.timer.is_running()
                        && !app.timer.strict()
                        && !app.focus_mode.active()
                        && w.focused(cx) == Some(app.focus.clone())
                        && Self::at_sentence(app, 0),
                    "unified ordinary timer action lost video focus or sentence repeat"
                );
                self.note("unified ordinary timer action returns keyboard to video and preserves sentence repeats", app)?;
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.focus(w, cx));
                app.handle(Action::FocusResume, w, cx);
                ensure!(
                    app.focus_mode.active(),
                    "FocusStart did not activate strict focus: {}",
                    app.status
                );
                // The assistant input may have a focus update queued behind
                // this handler. Let the loop apply the deferred video focus
                // instead of asserting synchronously on a racy frame.
                self.stage = 17;
                return Ok(false);
            }
            17 => {
                if w.focused(cx) != Some(app.focus.clone()) {
                    return Ok(false);
                }
                Self::keys(w, cx, &["shift-right"]);
                self.stage = 4;
            }
            4 => {
                if !Self::at_sentence(app, 1) {
                    return Ok(false);
                }
                self.note("FocusStart → actual right key changes sentence and keeps three repeats without a video click", app)?;
                Self::keys(w, cx, &["space"]);
                self.stage = 5;
            }
            5 => {
                if !app.media.player.snapshot().paused {
                    return Ok(false);
                }
                self.note(
                    "actual space key pauses video after computer focus starts",
                    app,
                )?;
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.focus(w, cx));
                Self::keys(w, cx, &["right", "space"]);
                self.stage = 6;
            }
            6 => {
                if !app.media.player.snapshot().paused {
                    return Ok(false);
                }
                let question_focus = app
                    .inputs
                    .textarea(crate::InputKey::Question)
                    .read(cx)
                    .focus_handle(cx);
                ensure!(
                    w.focused(cx) == Some(question_focus.clone())
                        && app
                            .media
                            .session
                            .video_sentence()
                            .is_some_and(|s| s.index == 1),
                    "focus mode intercepted editor arrows/space"
                );
                app.poll_focus_mode(w, cx);
                ensure!(
                    w.focused(cx) == Some(question_focus),
                    "poll stole editor focus"
                );
                self.note("question input keeps actual arrows/space and focus polling does not steal focus", app)?;
                app.stop_focus_mode(w, cx);
                app.handle(Action::FocusResume, w, cx);
                ensure!(
                    app.focus_mode.active(),
                    "FocusResume did not activate strict focus: {}",
                    app.status
                );
                self.stage = 18;
                return Ok(false);
            }
            18 => {
                if w.focused(cx) != Some(app.focus.clone()) {
                    return Ok(false);
                }
                Self::keys(w, cx, &["shift-left"]);
                self.stage = 7;
            }
            7 => {
                if !Self::at_sentence(app, 0) {
                    return Ok(false);
                }
                self.note(
                    "FocusResume → actual left key works without clicking the video",
                    app,
                )?;
                app.stop_focus_mode(w, cx);
                app.handle(Action::VideoStopSentenceRepeat, w, cx);
                app.handle(Action::Page("writing".into()), w, cx);
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.focus(w, cx));
                let input = w.focused(cx);
                app.handle(Action::FocusResume, w, cx);
                ensure!(
                    app.focus_mode.active() && w.focused(cx) == input,
                    "starting focus on a non-video page stole editor focus"
                );
                self.note(
                    "starting computer focus outside video preserves editor focus",
                    app,
                )?;
                app.stop_focus_mode(w, cx);
                self.stage = 10;
            }
            10 => {
                app.handle(Action::FocusResume, w, cx);
                Self::control(app, "紧急结束")?;
                ensure!(
                    app.focus_mode.active()
                        && app.timer.strict()
                        && native::options() & native::REQUIRED == native::REQUIRED,
                    "actual native start failed: {}",
                    app.status
                );
                let goal = app.timer.goal_seconds();
                app.handle(Action::TimerPause, w, cx);
                app.handle(Action::TimerReset, w, cx);
                app.handle(Action::Timer(5), w, cx);
                ensure!(
                    app.timer.goal_seconds() == goal && app.timer.strict(),
                    "ordinary timer actions bypassed focus"
                );
                self.note(
                    "actual AppKit kiosk flags and guarded pause/reset/duration",
                    app,
                )?;
                ensure!(
                    !app.prepare_close(cx) && app.chat_closing.is_none(),
                    "ordinary close bypassed focus"
                );
                self.note(
                    "native close and Quit handler's shared close path is blocked",
                    app,
                )?;
                app.handle(Action::Page("writing".into()), w, cx);
                ensure!(
                    app.page == "writing" && app.focus_mode.active(),
                    "in-app learning navigation blocked or exited kiosk"
                );
                self.note("Clarora modules stay usable inside computer focus", app)?;
                // Verify rendered bounds and real pointer clickability of both
                // 「想法」 and 「分心 +1」 during active computer focus on a normal
                // (non-fullscreen) page so future header refactors cannot hide
                // or drop them behind an early return.
                reset_control_bounds();
                app.video.fullscreen = false;
                cx.notify();
                let handle = w.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, cx| window.draw(cx).clear(cx));
                });
                self.stage = 19;
            }
            19 => {
                let Some(note_bounds) = control_bounds("computer-focus-note-toggle") else {
                    cx.notify();
                    let handle = w.window_handle();
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| window.draw(cx).clear(cx));
                    });
                    return Ok(false);
                };
                let distraction_bounds = control_bounds("computer-focus-distraction").context(
                    "computer-focus distraction button was not rendered in active computer focus",
                )?;
                let viewport = w.viewport_size();
                for (name, bounds) in [
                    ("computer-focus-note-toggle", note_bounds),
                    ("computer-focus-distraction", distraction_bounds),
                ] {
                    ensure!(
                        bounds.size.width > px(10.)
                            && bounds.size.height > px(10.)
                            && bounds.origin.x >= px(0.)
                            && bounds.origin.y >= px(0.)
                            && bounds.origin.x + bounds.size.width <= viewport.width + px(1.)
                            && bounds.origin.y + bounds.size.height <= viewport.height + px(1.),
                        "active computer-focus control {name} is clipped or off-screen: bounds={bounds:?}, viewport={viewport:?}"
                    );
                }
                let before_distractions = app.timer.distractions();
                let distraction_center = point(
                    distraction_bounds.origin.x + distraction_bounds.size.width / 2.,
                    distraction_bounds.origin.y + distraction_bounds.size.height / 2.,
                );
                let note_center = point(
                    note_bounds.origin.x + note_bounds.size.width / 2.,
                    note_bounds.origin.y + note_bounds.size.height / 2.,
                );
                let handle = w.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        window.draw(cx).clear(cx);
                        probe_mouse_click(window, cx, distraction_center);
                        window.draw(cx).clear(cx);
                        probe_mouse_click(window, cx, note_center);
                        window.draw(cx).clear(cx);
                    });
                });
                ensure!(
                    before_distractions == app.timer.distractions(),
                    "distraction count changed unexpectedly before click"
                );
                self.stage = 20;
            }
            20 => {
                if !app.focus_note_open {
                    return Ok(false);
                }
                ensure!(
                    app.focus_mode.active() && app.timer.distractions() >= 1 && app.focus_note_open,
                    "clicking rendered computer-focus controls did not record distraction or open focus note editor: active={}, distractions={}, note_open={}",
                    app.focus_mode.active(),
                    app.timer.distractions(),
                    app.focus_note_open
                );
                let body = "电脑专注实点记录的想法";
                app.set(crate::InputKey::FocusNote, body, w, cx);
                app.handle(Action::FocusNoteSave, w, cx);
                let saved_notes = focus_notes::list(&app.lib, 20)?;
                ensure!(
                    saved_notes.iter().any(|note| note.body == body),
                    "focus note saved during active computer focus did not persist"
                );
                let note_bounds = control_bounds("computer-focus-note-toggle")
                    .context("computer-focus note button missing after save")?;
                let note_center = point(
                    note_bounds.origin.x + note_bounds.size.width / 2.,
                    note_bounds.origin.y + note_bounds.size.height / 2.,
                );
                let handle = w.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        window.draw(cx).clear(cx);
                        probe_mouse_click(window, cx, note_center);
                        window.draw(cx).clear(cx);
                    });
                });
                self.stage = 21;
            }
            21 => {
                if app.focus_note_open {
                    return Ok(false);
                }
                self.note(
                    "active computer focus renders clickable note and distraction controls and persists both",
                    app,
                )?;
                let action = app.focus_control_primary_action();
                app.handle(action, w, cx);
                let action = app.focus_control_primary_action();
                app.handle(action, w, cx);
                ensure!(app.focus_mode.active(), "emergency countdown bypassed");
                self.note("emergency exit requires deliberate countdown", app)?;
                self.stage = 11;
            }
            11 => {
                if app.focus_mode.escape_remaining() != Some(0) {
                    return Ok(false);
                }
                let action = app.focus_control_primary_action();
                app.handle(action, w, cx);
                ensure!(
                    !app.focus_mode.active()
                        && !app.timer.strict()
                        && app.timer.paused()
                        && native::options() == self.baseline,
                    "emergency exit failed to restore native/timer state"
                );
                self.note(
                    "delayed emergency release restores original presentation and pauses timer",
                    app,
                )?;
                app.handle(Action::TimerReset, w, cx);
                app.handle(Action::FocusStart(1), w, cx);
                ensure!(app.focus_mode.active(), "second session failed");
                self.stage = 12;
            }
            12 => {
                if !app.timer.goal_met(focus_timer::now_ms()) {
                    return Ok(false);
                }
                ensure!(
                    app.focus_mode.active() && app.timer.is_running() && app.timer.strict(),
                    "minimum goal released computer focus or stopped learning"
                );
                self.note("minimum goal keeps computer focus and learning active", app)?;
                app.handle(Action::FocusFinish, w, cx);
                ensure!(
                    !app.focus_mode.active()
                        && !app.timer.focus()
                        && native::options() == self.baseline
                        && app.timer.recent()[0].review_pending,
                    "ending the round did not release the desktop and create a review"
                );
                let id = app.timer.recent()[0].id.clone();
                app.handle(Action::FocusReview(id, Some(2)), w, cx);
                ensure!(
                    app.timer.recent()[0].fatigue == Some(2)
                        && !app.timer.recent()[0].review_pending
                );
                self.note(
                    "explicit finish releases native restrictions and records fatigue",
                    app,
                )?;
                app.handle(Action::TimerReset, w, cx);
                app.handle(Action::FocusStart(60), w, cx);
                app.focus_mode.expire_safety_limit();
                app.poll_focus_mode(w, cx);
                ensure!(
                    !app.focus_mode.active()
                        && app.timer.is_running()
                        && app.timer.focus()
                        && !app.timer.strict()
                        && native::options() == self.baseline,
                    "independent computer unlock changed the learning round"
                );
                self.note("safety cap unlocks computer while learning continues", app)?;
                app.handle(Action::TimerReset, w, cx);
                app.lib.db()?.execute_batch("CREATE TRIGGER reject_focus BEFORE UPDATE ON app_settings WHEN NEW.key='focus_timer_v1' BEGIN SELECT RAISE(ABORT,'focus fixture failure'); END;")?;
                app.handle(Action::FocusStart(60), w, cx);
                ensure!(
                    !app.focus_mode.active() && native::options() == self.baseline,
                    "start persistence failure leaked kiosk flags"
                );
                app.lib.db()?.execute_batch("DROP TRIGGER reject_focus;")?;
                self.note(
                    "failed start restores native options and never leaves half-active session",
                    app,
                )?;
                #[cfg(target_os = "macos")]
                self.check_recovery(app, w, cx)?;
                Theme::change(ThemeMode::Dark, None, cx);
                design::apply(cx);
                Self::keys(w, cx, &[]);
                self.stage = 13;
            }
            13 => {
                let colors = label_colors();
                ensure!(
                    ["computer-focus", "timer-confirmation"]
                        .iter()
                        .all(|control| ["Light", "Dark"].iter().all(|mode| colors
                            .iter()
                            .any(|r| r["control"] == *control && r["theme"] == *mode))),
                    "missing painted label color evidence: {colors:?}"
                );
                ensure!(
                    colors
                        .iter()
                        .all(|r| r["contrast"].as_f64().is_some_and(|c| c >= 4.5)),
                    "painted focus label has insufficient contrast: {colors:?}"
                );
                self.note("actual painted computer-focus and next-focus labels have contrast at least 4.5:1 in light and dark themes", app)?;
                if let Some(mode) = self.original_theme {
                    Theme::change(mode, None, cx);
                    design::apply(cx);
                }
                app.handle(Action::Page("writing".into()), w, cx);
                app.handle(Action::TimerReset, w, cx);
                app.handle(Action::TimerPause, w, cx);
                ensure!(app.timer.is_running() && !app.focus_mode.active());
                reset_control_bounds();
                Self::keys(w, cx, &[]);
                self.stage = 22;
            }
            22 => {
                let Some(bounds) = control_bounds("focus-distraction") else {
                    return Ok(false);
                };
                let center = bounds.center();
                ensure!(
                    Bounds {
                        origin: Point::default(),
                        size: w.viewport_size()
                    }
                    .contains(&center)
                );
                let handle = w.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, w, cx| {
                        w.draw(cx).clear(cx);
                        probe_mouse_click(w, cx, center);
                    });
                });
                self.stage = 23;
            }
            23 => {
                let saved = focus_timer::Timer::load(&app.lib, focus_timer::now_ms())?.timer;
                ensure!(
                    app.timer.distractions() == 1
                        && saved.distractions() == 1
                        && app.timer.is_running(),
                    "ordinary focus distraction click must save exactly once without pausing"
                );
                self.note(
                    "ordinary focus renders a direct distraction button and persists one click",
                    app,
                )?;
                if app.assistant_open {
                    app.handle(Action::Assistant, w, cx);
                }
                reset_control_bounds();
                app.dismiss_all_feedback();
                app.report_status(FeedbackKind::Info, "Dismissal pointer fixture".into());
                cx.notify();
                Self::keys(w, cx, &[]);
                self.stage = 24;
            }
            24 => {
                let Some(close) = control_bounds("feedback-dismiss-info") else {
                    return Ok(false);
                };
                let center = close.center();
                ensure!(
                    center.y > w.viewport_size().height / 2.,
                    "feedback close overlaps the header"
                );
                if let Some(since) = self.feedback_hover_since {
                    if since.elapsed() < Duration::from_millis(3150) {
                        return Ok(false);
                    }
                    app.tick_feedback();
                    ensure!(
                        app.has_feedback(),
                        "feedback expired while the pointer was on Close"
                    );
                } else {
                    let handle = w.window_handle();
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, w, cx| {
                            w.dispatch_event(
                                PlatformInput::MouseMove(MouseMoveEvent {
                                    position: center,
                                    pressed_button: None,
                                    modifiers: Modifiers::default(),
                                }),
                                cx,
                            );
                        });
                    });
                    self.feedback_hover_since = Some(Instant::now());
                    return Ok(false);
                }
                let handle = w.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, w, cx| {
                        w.draw(cx).clear(cx);
                        probe_mouse_click(w, cx, center);
                    });
                });
                self.stage = 25;
            }
            25 => {
                ensure!(
                    !app.has_feedback() && !app.assistant_open,
                    "feedback still visible: {}, assistant open: {}",
                    app.has_feedback(),
                    app.assistant_open
                );
                self.note("feedback close stays away from the header and does not open the learning assistant", app)?;
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }

    #[cfg(target_os = "macos")]
    fn check_recovery(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        use focus_mode_ui::recovery::probe;

        app.handle(Action::FocusStart(60), window, cx);
        ensure!(
            app.focus_mode.active(),
            "foreground loss fixture did not start"
        );
        let previous_id = probe::id()?;
        simulate_app_deactivation();
        ensure!(
            native::options() == self.baseline,
            "presentation restrictions survived application deactivation"
        );
        app.poll_focus_mode(window, cx);
        ensure!(
            !app.focus_mode.active()
                && app.timer.paused()
                && !app.timer.strict()
                && app.timer.distractions() == 1,
            "foreground loss did not clear the session and pause the timer"
        );
        self.note(
            "AppKit deactivation releases restrictions and pauses the timer",
            app,
        )?;

        // An occupied key must fail before changing the active ordinary timer.
        app.handle(Action::TimerPause, window, cx);
        let goal = app.timer.goal_seconds();
        probe::with_reserved_shortcut(|| {
            app.handle(Action::FocusResume, window, cx);
            ensure!(
                !app.focus_mode.active()
                    && native::options() == self.baseline
                    && app.timer.goal_seconds() == goal
                    && app.timer.is_running()
                    && !app.timer.strict()
                    && app.status.contains(focus_mode_ui::EXIT_SHORTCUT),
                "hot key registration failure applied restrictions or changed the timer"
            );
            Ok(())
        })?;
        self.note(
            "occupied global shortcut leaves the desktop and ordinary timer usable",
            app,
        )?;

        app.handle(Action::FocusResume, window, cx);
        let current_id = probe::id()?;
        ensure!(
            app.focus_mode.active() && current_id != previous_id,
            "shortcut was not rearmed"
        );
        probe::dispatch_shortcut(previous_id)?;
        app.poll_focus_mode(window, cx);
        ensure!(
            app.focus_mode.active() && native::options() & native::REQUIRED == native::REQUIRED,
            "late hot key event ended the next session"
        );
        self.note(
            "late shortcut event cannot affect the next focus session",
            app,
        )?;
        app.handle(Action::FocusEmergency, window, cx);
        ensure!(
            app.focus_mode
                .escape_remaining()
                .is_some_and(|remaining| remaining > 0)
        );
        probe::dispatch_shortcut(current_id)?;
        ensure!(
            native::options() == self.baseline,
            "Carbon shortcut did not immediately restore AppKit options"
        );
        app.poll_focus_mode(window, cx);
        let saved = focus_timer::Timer::load(&app.lib, focus_timer::now_ms())?.timer;
        ensure!(
            !app.focus_mode.active()
                && app.focus_mode.escape_remaining().is_none()
                && app.timer.paused()
                && saved.paused()
                && !saved.strict()
                && saved.distractions() == 1
                && saved.goal_seconds() == 60,
            "global shortcut did not save the paused timer"
        );
        self.note(
            "Carbon shortcut bypasses the button countdown and saves the paused timer",
            app,
        )?;

        app.handle(Action::FocusResume, window, cx);
        let id = probe::id()?;
        app.lib.db()?.execute_batch("CREATE TRIGGER reject_focus_stop BEFORE UPDATE ON app_settings WHEN NEW.key='focus_timer_v1' BEGIN SELECT RAISE(ABORT,'focus stop fixture failure'); END;")?;
        probe::dispatch_shortcut(id)?;
        app.poll_focus_mode(window, cx);
        ensure!(
            !app.focus_mode.active()
                && native::options() == self.baseline
                && app.status.contains("电脑专注已解除，但暂停计时失败"),
            "failed pause persistence left the desktop restricted"
        );
        app.lib
            .db()?
            .execute_batch("DROP TRIGGER reject_focus_stop;")?;
        probe::with_reserved_shortcut(|| Ok(()))?;
        self.note(
            "failed pause save still releases restrictions and unregisters the shortcut",
            app,
        )?;
        Ok(())
    }

    fn measure_bars(
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<Vec<Value>> {
        let original = cx.theme().mode;
        let fullscreen = app.video.fullscreen;
        let result = (|| {
            let mut rows = vec![];
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, None, cx);
                design::apply(cx);
                for full in [false, true] {
                    app.video.fullscreen = full;
                    for width in [420., 760., 1240.] {
                        for (name, mut bar) in [
                            ("unified-focus-header", app.computer_focus_control(cx)),
                            ("timer-status-only", app.focus_timer_bar(window, cx)),
                        ] {
                            let measured = bar.layout_as_root(
                                size(
                                    AvailableSpace::Definite(px(width)),
                                    AvailableSpace::MaxContent,
                                ),
                                window,
                                cx,
                            );
                            let height = f32::from(measured.height);
                            ensure!(
                                f32::from(measured.width) <= width + 1.
                                    && (30. ..=160.).contains(&height),
                                "focus bar overflow: {name}, {mode:?}, fullscreen={full}, width={width}, measured={measured:?}"
                            );
                            rows.push(json!({"bar":name,"theme":format!("{mode:?}"),"fullscreen":full,"available_width":width,"width":f32::from(measured.width),"height":height}));
                        }
                    }
                }
            }
            Ok(rows)
        })();
        app.video.fullscreen = fullscreen;
        Theme::change(original, None, cx);
        design::apply(cx);
        result
    }
    fn at_sentence(app: &AppView, index: usize) -> bool {
        let state = app.media.player.snapshot();
        app.video.sentence_repeat.is_some()
            && app.media.session.video_sentence().is_some_and(|s| {
                s.index == index
                    && state.position >= s.range.0 - 0.05
                    && state.position < s.range.0 + 1.
                    && state
                        .sentence_repeat
                        .as_ref()
                        .is_some_and(|r| r.request_id == s.request_id)
            })
    }
    fn keys(window: &Window, cx: &mut Context<AppView>, keys: &[&str]) {
        let handle = window.window_handle();
        let os = cx.platform_info().os;
        let keys = keys
            .iter()
            .map(|key| Keystroke::parse_with_os(key, os).expect("probe key"))
            .collect::<Vec<_>>();
        cx.defer(move |cx| {
            let _ = handle.update(cx, move |_, w, cx| {
                w.draw(cx).clear(cx);
                for key in keys {
                    w.dispatch_keystroke(key, cx);
                }
            });
        });
    }
    fn report(&self, passed: bool, error: Option<String>) -> Result<()> {
        fs::write(
            self.out.join("focus-mode-report.json"),
            serde_json::to_vec_pretty(
                &json!({"passed":passed,"error":error,"cases":self.cases,"top_bar_layouts":self.layouts.lock().unwrap().clone(),"focus_label_colors":label_colors(),"inactive_hidden_window":true,"real_appkit_options":true,"actual_appview_actions":true,"shortcut_fixture":"OS registration and in-process Carbon event, no system keystrokes","deactivation_fixture":"process-local AppKit notification","physical_shortcuts_fullscreen_multimonitor_verified":false}),
            )?,
        )?;
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn simulate_app_deactivation() {
    use objc2::{class, msg_send, runtime::AnyObject};

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {
        static NSApplicationDidResignActiveNotification: *const AnyObject;
    }
    // Post to this process's notification center only. The diagnostic stays inactive.
    unsafe {
        let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![center, postNotificationName: NSApplicationDidResignActiveNotification, object: app];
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
    fn cleanup(&mut self, app: &mut AppView, window: &mut Window, cx: &mut Context<AppView>) {
        app.stop_focus_mode(window, cx);
    }
    fn completed(&mut self) -> Result<()> {
        self.report(true, None)
    }
}
