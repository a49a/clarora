use anyhow::{Context, Result, ensure};
use libloading::Library;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    ffi::{CStr, CString, c_char, c_int, c_void},
    future::Future,
    path::Path,
    pin::Pin,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    task::{Context as TaskContext, Poll, Waker},
    thread,
    time::{Duration, Instant},
};
/// Shared media seek step for keyboard and transport controls.
pub const SEEK_STEP: f64 = 2.;
/// Per-file mpv title prefix used to associate a native range load with its request.
pub const RANGE_TITLE_PREFIX: &str = "__clarora_range_";
/// Shared playback-rate range and slider step for every study surface.
pub const RATE_MIN: f64 = 0.5;
pub const RATE_MAX: f64 = 2.;
pub const RATE_STEP: f64 = 0.05;

/// Clamp a requested rate to the supported range and snap it to 0.05×.
pub fn normalize_rate(rate: f64) -> f64 {
    if !rate.is_finite() {
        return 1.;
    }
    let stepped = (rate / RATE_STEP).round() * RATE_STEP;
    let clamped = stepped.clamp(RATE_MIN, RATE_MAX);
    // Remove binary floating point tails such as 1.1500000000000001.
    (clamped * 100.).round() / 100.
}

pub fn step_rate(rate: f64, direction: i8) -> f64 {
    normalize_rate(normalize_rate(rate) + f64::from(direction.signum()) * RATE_STEP)
}

/// Compact transport label, e.g. `1×`, `1.25×`, `1.5×`.
pub fn rate_label(rate: f64) -> String {
    let mut text = format!("{:.2}", normalize_rate(rate));
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    format!("{text}×")
}

/// Fixed two-decimal readout used inside the speed panel, e.g. `1.00×`.
pub fn rate_precise_label(rate: f64) -> String {
    format!("{:.2}×", normalize_rate(rate))
}

/// Preset capsule label that keeps one decimal for whole/half rates, e.g.
/// `0.75×`, `1.0×`, `1.25×`, `1.5×`.
pub fn rate_preset_label(rate: f64) -> String {
    let mut text = format!("{:.2}", normalize_rate(rate));
    if text.ends_with('0') {
        text.pop();
    }
    format!("{text}×")
}

#[repr(C)]
struct Param {
    kind: c_int,
    data: *mut c_void,
}
#[repr(C)]
union NodeData {
    string: *mut c_char,
    flag: c_int,
    integer: i64,
    double: f64,
    list: *mut NodeList,
}
#[repr(C)]
struct Node {
    data: NodeData,
    format: c_int,
}
#[repr(C)]
struct NodeList {
    num: c_int,
    values: *mut Node,
    keys: *mut *mut c_char,
}
#[repr(C)]
struct Event {
    id: c_int,
    error: c_int,
    reply: u64,
    data: *mut c_void,
}
#[repr(C)]
struct EndFile {
    reason: c_int,
    error: c_int,
}
type Handle = *mut c_void;
struct Api {
    _library: Library,
    create: unsafe extern "C" fn() -> Handle,
    initialize: unsafe extern "C" fn(Handle) -> c_int,
    destroy: unsafe extern "C" fn(Handle),
    option: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    property: unsafe extern "C" fn(Handle, *const c_char, c_int, *mut c_void) -> c_int,
    set: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    command: unsafe extern "C" fn(Handle, *const *const c_char) -> c_int,
    wait_event: unsafe extern "C" fn(Handle, f64) -> *const Event,
    error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    node_free: unsafe extern "C" fn(*mut Node),
    render_create: unsafe extern "C" fn(*mut Handle, Handle, *mut Param) -> c_int,
    render_free: unsafe extern "C" fn(Handle),
    render: unsafe extern "C" fn(Handle, *mut Param) -> c_int,
    update: unsafe extern "C" fn(Handle) -> u64,
    update_callback:
        unsafe extern "C" fn(Handle, Option<unsafe extern "C" fn(*mut c_void)>, *mut c_void),
    wakeup_callback:
        unsafe extern "C" fn(Handle, Option<unsafe extern "C" fn(*mut c_void)>, *mut c_void),
}
impl Api {
    unsafe fn load() -> Result<Self> {
        let names = if cfg!(windows) {
            vec!["mpv-2.dll", "libmpv-2.dll"]
        } else {
            vec!["libmpv.2.dylib", "libmpv.dylib"]
        };
        let mut loaded = None;
        for path in crate::runtime::library_candidates(&names) {
            if let Ok(lib) = unsafe { Library::new(path) } {
                loaded = Some(lib);
                break;
            }
        }
        let lib = loaded.context(
            "未找到 libmpv。Mac 安装 brew install mpv；Windows 将 mpv-2.dll 与运行依赖放在程序旁",
        )?;
        macro_rules! sym {
            ($name:literal) => {
                *unsafe { lib.get(concat!($name, "\0").as_bytes())? }
            };
        }
        Ok(Self {
            create: sym!("mpv_create"),
            initialize: sym!("mpv_initialize"),
            destroy: sym!("mpv_terminate_destroy"),
            option: sym!("mpv_set_option_string"),
            property: sym!("mpv_get_property"),
            set: sym!("mpv_set_property_string"),
            command: sym!("mpv_command"),
            wait_event: sym!("mpv_wait_event"),
            error_string: sym!("mpv_error_string"),
            node_free: sym!("mpv_free_node_contents"),
            render_create: sym!("mpv_render_context_create"),
            render_free: sym!("mpv_render_context_free"),
            render: sym!("mpv_render_context_render"),
            update: sym!("mpv_render_context_update"),
            update_callback: sym!("mpv_render_context_set_update_callback"),
            wakeup_callback: sym!("mpv_set_wakeup_callback"),
            _library: lib,
        })
    }
}
unsafe fn node_json(node: &Node) -> Value {
    unsafe {
        match node.format {
            1 => {
                if node.data.string.is_null() {
                    Value::Null
                } else {
                    json!(CStr::from_ptr(node.data.string).to_string_lossy())
                }
            }
            3 => json!(node.data.flag != 0),
            4 => json!(node.data.integer),
            5 => json!(node.data.double),
            7 | 8 => {
                let list = &*node.data.list;
                if list.num <= 0 {
                    return if node.format == 7 {
                        json!([])
                    } else {
                        json!({})
                    };
                }
                let values = std::slice::from_raw_parts(list.values, list.num as usize);
                if node.format == 7 {
                    Value::Array(values.iter().map(|n| node_json(n)).collect())
                } else {
                    let keys = std::slice::from_raw_parts(list.keys, list.num.max(0) as usize);
                    Value::Object(
                        keys.iter()
                            .zip(values)
                            .map(|(k, v)| {
                                (
                                    CStr::from_ptr(*k).to_string_lossy().into_owned(),
                                    node_json(v),
                                )
                            })
                            .collect(),
                    )
                }
            }
            _ => Value::Null,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct SentenceRepeat {
    pub request_id: u64,
    pub path: String,
    pub start: f64,
    pub end: f64,
    /// Includes the first play. None repeats until explicitly stopped.
    pub total_plays: Option<u32>,
    pub current_play: u32,
    pub finished: bool,
}
struct RunningSentenceRepeat {
    state: SentenceRepeat,
    initial_seek_seen: bool,
    armed: bool,
    pending_seek: Option<PendingSentenceSeek>,
    audio_only: bool,
}
struct PendingSentenceSeek {
    target: f64,
    paused: bool,
}
/// Keep a timeline seek inside one sentence. The open end is intentionally just
/// before B, so a paused click at/after B cannot itself finish the sentence.
pub fn sentence_seek_target(start: f64, end: f64, time: f64) -> Result<f64> {
    ensure!(
        start.is_finite() && end.is_finite() && time.is_finite(),
        "字幕定位时间无效"
    );
    ensure!(start >= 0. && end > start, "字幕定位范围无效");
    let margin = 0.001_f64.min((end - start) * 0.1);
    Ok(time.clamp(start, (end - margin).max(start)))
}
#[derive(Clone, Default, Debug, serde::Serialize)]
pub struct RenderStats {
    pub rendered_frames: u64,
    pub render_microseconds: u64,
    pub allocated_bytes: u64,
    /// Actual libmpv hwdec-current. `no` means software decoding.
    pub decoder: String,
    pub pixel_format: String,
}
#[derive(Default)]
struct FrameEventState {
    revision: AtomicU64,
    next_id: AtomicU64,
    waiters: Mutex<BTreeMap<u64, Waker>>,
}
/// Broadcast revision notification: no frame queue, and each subscriber keeps
/// its own waker. A late subscriber observes the newest revision immediately.
#[derive(Clone, Default)]
pub struct FrameEvents(Arc<FrameEventState>);
impl FrameEvents {
    pub fn revision(&self) -> u64 {
        self.0.revision.load(Ordering::Acquire)
    }
    pub fn changed(&self, after: u64) -> FrameChanged {
        FrameChanged {
            events: self.clone(),
            after,
            id: self.0.next_id.fetch_add(1, Ordering::Relaxed),
        }
    }
    fn publish(&self) -> u64 {
        let (revision, waiters) = {
            let mut waiters = self
                .0
                .waiters
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let revision = self.0.revision.fetch_add(1, Ordering::AcqRel) + 1;
            (revision, std::mem::take(&mut *waiters))
        };
        for (_, waker) in waiters {
            waker.wake();
        }
        revision
    }
}
pub struct FrameChanged {
    events: FrameEvents,
    after: u64,
    id: u64,
}
impl Future for FrameChanged {
    type Output = u64;
    fn poll(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<u64> {
        let mut waiters = self
            .events
            .0
            .waiters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let revision = self.events.revision();
        if revision != self.after {
            waiters.remove(&self.id);
            Poll::Ready(revision)
        } else {
            waiters.insert(self.id, cx.waker().clone());
            Poll::Pending
        }
    }
}
impl Drop for FrameChanged {
    fn drop(&mut self) {
        self.events
            .0
            .waiters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.id);
    }
}
#[derive(Clone, Default)]
pub struct FrameSnapshot {
    pub load_revision: u64,
    pub path: String,
    pub frame: Option<Arc<gpui::RenderImage>>,
    pub frame_revision: u64,
    pub frame_width: u32,
    pub frame_height: u32,
    pub render_stats: RenderStats,
}

#[derive(Clone, Default)]
pub struct Playback {
    pub initialized: bool,
    /// Advances only when libmpv confirms a new file has loaded, even for the same path.
    pub load_revision: u64,
    /// Non-zero for an application-issued native range request. The value is
    /// read back from mpv's per-file title option so rapid same-path reloads
    /// cannot be mistaken for an older request.
    pub range_request_id: u64,
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub eof: bool,
    pub path: String,
    pub subtitle: String,
    pub subtitle_is_bitmap: bool,
    pub primary_subtitles_visible: bool,
    pub secondary_subtitles_visible: bool,
    pub tracks: Vec<Value>,
    pub frame: Option<Arc<gpui::RenderImage>>,
    pub frame_revision: u64,
    pub frame_width: u32,
    pub frame_height: u32,
    pub render_stats: RenderStats,
    pub sentence_repeat: Option<SentenceRepeat>,
    pub error: String,
}
/// Compare every state field consumed by the UI, including paused errors and
/// clearing an old frame. Progress alone cannot signal those transitions.
pub fn visible_changed(before: &Playback, after: &Playback) -> bool {
    let frame_changed = match (&before.frame, &after.frame) {
        (Some(left), Some(right)) => !Arc::ptr_eq(left, right),
        (None, None) => false,
        _ => true,
    };
    frame_changed || controls_changed(before, after)
}
/// Controls and subtitles retain their own clock; decoding a new frame alone
/// must not make the 50 ms controls poll responsible for frame delivery.
pub fn controls_changed(before: &Playback, after: &Playback) -> bool {
    before.initialized != after.initialized
        || before.range_request_id != after.range_request_id
        || (before.position - after.position).abs() > 0.01
        || before.duration != after.duration
        || before.paused != after.paused
        || before.eof != after.eof
        || before.path != after.path
        || before.subtitle != after.subtitle
        || before.subtitle_is_bitmap != after.subtitle_is_bitmap
        || before.primary_subtitles_visible != after.primary_subtitles_visible
        || before.secondary_subtitles_visible != after.secondary_subtitles_visible
        || before.tracks != after.tracks
        || before.sentence_repeat != after.sentence_repeat
        || before.error != after.error
}
enum Message {
    Wake,
    Command(Vec<String>),
    Set(String, String),
    Subtitles(bool),
    RepeatSentence(SentenceRepeat),
    SeekSentenceRepeat {
        path: String,
        request_id: u64,
        time: f64,
    },
    ClearSentenceRepeat,
    Close,
}
pub struct Player {
    tx: mpsc::Sender<Message>,
    next_sentence_repeat_id: AtomicU64,
    pub state: Arc<Mutex<Playback>>,
    worker: Option<thread::JoinHandle<()>>,
    render_signal: Arc<RenderSignal>,
    frame_events: FrameEvents,
}
impl Player {
    pub fn new() -> Self {
        Self::with_audio_device(true)
    }
    /// Render/clock validation on CI without requiring an interactive sound device.
    pub fn without_audio_device() -> Self {
        Self::with_audio_device(false)
    }
    fn with_audio_device(audio_device: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        let state = Arc::new(Mutex::new(Playback {
            paused: true,
            ..Default::default()
        }));
        let shared = state.clone();
        let render_signal = Arc::new(RenderSignal::default());
        let worker_signal = render_signal.clone();
        let frame_events = FrameEvents::default();
        let worker_events = frame_events.clone();
        let wake = Arc::new(CoreWake {
            tx: tx.clone(),
            pending: std::sync::atomic::AtomicBool::new(false),
        });
        let worker = thread::spawn(move || {
            if let Err(e) = worker(
                rx,
                shared.clone(),
                audio_device,
                worker_signal,
                worker_events.clone(),
                wake,
            ) {
                if let Ok(mut s) = shared.lock() {
                    s.error = e.to_string();
                }
                worker_events.publish();
            }
        });
        Self {
            tx,
            next_sentence_repeat_id: AtomicU64::new(1),
            state,
            worker: Some(worker),
            render_signal,
            frame_events,
        }
    }
    pub fn command(&self, args: impl IntoIterator<Item = impl Into<String>>) {
        let _ = self
            .tx
            .send(Message::Command(args.into_iter().map(Into::into).collect()));
    }
    pub fn frame_events(&self) -> FrameEvents {
        self.frame_events.clone()
    }
    /// Physical viewport pixels. Updates are coalesced in one shared target,
    /// so layout passes cannot create a queue of stale resize messages.
    pub fn set_video_target(&self, width: u32, height: u32, visible: bool) {
        let target = VideoTarget {
            width,
            height,
            visible: visible && width > 0 && height > 0,
        };
        let mut state = self
            .render_signal
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.target != target {
            state.target = target;
            state.dirty = true;
            self.render_signal.changed.notify_one();
        }
    }
    pub fn set(&self, key: &str, value: impl ToString) {
        let _ = self.tx.send(Message::Set(key.into(), value.to_string()));
    }
    pub fn set_subtitles_visible(&self, visible: bool) {
        let _ = self.tx.send(Message::Subtitles(visible));
    }
    /// Repeats one fixed subtitle range without reloading the active media.
    pub fn repeat_sentence(
        &self,
        path: &Path,
        start: f64,
        end: f64,
        total_plays: Option<u32>,
    ) -> Result<u64> {
        ensure!(start.is_finite() && end.is_finite(), "字幕时间无效");
        ensure!(start >= 0. && end > start, "字幕结束时间必须晚于开始时间");
        ensure!(
            total_plays.is_none_or(|count| count > 0 && count <= i32::MAX as u32),
            "重复次数无效"
        );
        ensure!(!path.as_os_str().is_empty(), "请先打开视频");
        let request_id = self.next_sentence_repeat_id.fetch_add(1, Ordering::Relaxed);
        self.tx
            .send(Message::RepeatSentence(SentenceRepeat {
                request_id,
                path: path.to_string_lossy().into_owned(),
                start,
                end,
                total_plays,
                current_play: 1,
                finished: false,
            }))
            .context("播放器已关闭")?;
        Ok(request_id)
    }
    pub fn clear_sentence_repeat(&self) {
        let _ = self.tx.send(Message::ClearSentenceRepeat);
    }
    /// Seek an active sentence repeat without resetting its count or pause state.
    /// Stale and finished requests are left untouched.
    pub fn seek_sentence_repeat(&self, path: &Path, request_id: u64, time: f64) -> Result<()> {
        ensure!(!path.as_os_str().is_empty(), "请先打开视频");
        ensure!(time.is_finite(), "播放位置无效");
        self.tx
            .send(Message::SeekSentenceRepeat {
                path: path.to_string_lossy().into_owned(),
                request_id,
                time,
            })
            .context("播放器已关闭")
    }
    pub fn open(&self, path: &Path) {
        self.open_range(path, 0., 0., false);
    }
    pub fn open_range(&self, path: &Path, start: f64, end: f64, paused: bool) {
        self.open_range_requested(path, start, end, paused, 0);
    }
    /// Load a range and tag the mpv file-local title so the worker can publish
    /// the request identity atomically with FILE_LOADED, even for the same path.
    pub fn open_range_requested(
        &self,
        path: &Path,
        start: f64,
        end: f64,
        paused: bool,
        request_id: u64,
    ) {
        self.load_range(path, start, end, paused, request_id, false);
    }

    pub fn open_preview(&self, path: &Path, bili: bool) {
        self.load_range(path, 0., 0., false, 0, bili);
    }

    fn load_range(
        &self,
        path: &Path,
        start: f64,
        end: f64,
        paused: bool,
        request_id: u64,
        bili: bool,
    ) {
        self.clear_sentence_repeat();
        self.set("pause", "yes");
        self.set("ab-loop-a", "no");
        self.set("ab-loop-b", "no");
        self.set("loop-file", "no");
        let mut options = if end > start {
            format!("start={start},end={end}")
        } else {
            format!("start={start},end=none")
        };
        if bili {
            options.push_str(
                ",referrer=https://www.bilibili.com/,user-agent=Mozilla/5.0 Clarora-GPUI",
            );
        }
        if request_id != 0 {
            options.push_str(&format!(
                ",force-media-title={RANGE_TITLE_PREFIX}{request_id}"
            ));
        }
        self.command([
            "loadfile".into(),
            path.to_string_lossy().into_owned(),
            "replace".into(),
            "-1".into(),
            options,
        ]);
        self.set("pause", if paused { "yes" } else { "no" });
    }
    pub fn snapshot(&self) -> Playback {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }
    /// Lightweight snapshot for the 30-60 FPS frame-delivery loop so it never
    /// deep-clones track JSON lists, subtitles, or error strings on the UI thread.
    pub fn frame_snapshot(&self) -> FrameSnapshot {
        self.state
            .lock()
            .map(|s| FrameSnapshot {
                load_revision: s.load_revision,
                path: s.path.clone(),
                frame: s.frame.clone(),
                frame_revision: s.frame_revision,
                frame_width: s.frame_width,
                frame_height: s.frame_height,
                render_stats: s.render_stats.clone(),
            })
            .unwrap_or_default()
    }
}
impl Default for Player {
    fn default() -> Self {
        Self::new()
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.tx.send(Message::Close);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
struct ContextOwner<'a> {
    api: &'a Api,
    handle: Handle,
}
impl Drop for ContextOwner<'_> {
    fn drop(&mut self) {
        unsafe {
            (self.api.wakeup_callback)(self.handle, None, std::ptr::null_mut());
            (self.api.destroy)(self.handle)
        }
    }
}
struct CoreWake {
    tx: mpsc::Sender<Message>,
    pending: std::sync::atomic::AtomicBool,
}
unsafe extern "C" fn wake_core(data: *mut c_void) {
    let signal = unsafe { &*(data as *const CoreWake) };
    if !signal.pending.swap(true, Ordering::AcqRel) {
        let _ = signal.tx.send(Message::Wake);
    }
}
#[derive(Clone, Copy, PartialEq)]
struct VideoTarget {
    width: u32,
    height: u32,
    visible: bool,
}
struct RenderSignalState {
    target: VideoTarget,
    source: (u32, u32),
    generation: u64,
    dirty: bool,
    pending: bool,
    closed: bool,
}
struct RenderSignal {
    state: Mutex<RenderSignalState>,
    changed: Condvar,
}
impl Default for RenderSignal {
    fn default() -> Self {
        Self {
            state: Mutex::new(RenderSignalState {
                target: VideoTarget {
                    width: 960,
                    height: 540,
                    visible: true,
                },
                source: (0, 0),
                generation: 0,
                dirty: false,
                pending: false,
                closed: false,
            }),
            changed: Condvar::new(),
        }
    }
}
impl RenderSignal {
    fn source(&self, source: (u32, u32), new_media: bool) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.source != source || new_media {
            state.source = source;
            state.generation += 1;
            state.dirty = true;
            self.changed.notify_one();
        }
    }
}
unsafe extern "C" fn wake_render(data: *mut c_void) {
    let signal = unsafe { &*(data as *const RenderSignal) };
    let mut state = signal
        .state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.pending = true;
    signal.changed.notify_one();
}
fn clear_frame(shared: &Mutex<Playback>, events: &FrameEvents) {
    let mut state = shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.frame.take().is_some() || state.frame_width != 0 || state.frame_height != 0 {
        state.frame_width = 0;
        state.frame_height = 0;
        state.frame_revision = events.revision() + 1;
        events.publish();
    }
}
/// Select content pixels, rather than letterboxing into an arbitrary target.
/// Never upscale a source, and bound CPU conversion + each GPUI upload to 14 MiB.
fn render_dimensions(target: VideoTarget, source: (u32, u32)) -> Option<(u32, u32)> {
    if !target.visible || source.0 == 0 || source.1 == 0 {
        return None;
    }
    let (sw, sh) = (f64::from(source.0), f64::from(source.1));
    let scale = (f64::from(target.width) / sw)
        .min(f64::from(target.height) / sh)
        .min(1.)
        .min(4096. / sw.max(sh))
        .min(((2560. * 1440.) / (sw * sh)).sqrt());
    Some((
        (sw * scale).floor().max(1.) as u32,
        (sh * scale).floor().max(1.) as u32,
    ))
}
/// Set the alpha byte (`pixel[3] = 255`) on every packed 4-byte `bgr0` pixel.
/// Uses SIMD on aarch64/x86_64 so even unoptimized dev builds sustain 60 FPS at 1080p+.
fn fill_opaque_alpha(buffer: &mut [u8]) {
    let mut offset = 0usize;
    #[cfg(all(target_arch = "aarch64", target_endian = "little"))]
    unsafe {
        use std::arch::aarch64::{vdupq_n_u32, vld1q_u32, vorrq_u32, vst1q_u32};
        let mask = vdupq_n_u32(0xFF00_0000);
        let len = buffer.len();
        let ptr = buffer.as_mut_ptr();
        while offset + 64 <= len {
            let p0 = ptr.add(offset) as *mut u32;
            let p1 = ptr.add(offset + 16) as *mut u32;
            let p2 = ptr.add(offset + 32) as *mut u32;
            let p3 = ptr.add(offset + 48) as *mut u32;
            vst1q_u32(p0, vorrq_u32(vld1q_u32(p0), mask));
            vst1q_u32(p1, vorrq_u32(vld1q_u32(p1), mask));
            vst1q_u32(p2, vorrq_u32(vld1q_u32(p2), mask));
            vst1q_u32(p3, vorrq_u32(vld1q_u32(p3), mask));
            offset += 64;
        }
        while offset + 16 <= len {
            let p = ptr.add(offset) as *mut u32;
            vst1q_u32(p, vorrq_u32(vld1q_u32(p), mask));
            offset += 16;
        }
    }
    #[cfg(all(target_arch = "x86_64", target_endian = "little"))]
    unsafe {
        use std::arch::x86_64::{_mm_loadu_si128, _mm_or_si128, _mm_set1_epi32, _mm_storeu_si128};
        let mask = _mm_set1_epi32(0xFF00_0000_u32 as i32);
        let len = buffer.len();
        let ptr = buffer.as_mut_ptr();
        while offset + 64 <= len {
            let p0 = ptr.add(offset) as *mut _;
            let p1 = ptr.add(offset + 16) as *mut _;
            let p2 = ptr.add(offset + 32) as *mut _;
            let p3 = ptr.add(offset + 48) as *mut _;
            _mm_storeu_si128(p0, _mm_or_si128(_mm_loadu_si128(p0), mask));
            _mm_storeu_si128(p1, _mm_or_si128(_mm_loadu_si128(p1), mask));
            _mm_storeu_si128(p2, _mm_or_si128(_mm_loadu_si128(p2), mask));
            _mm_storeu_si128(p3, _mm_or_si128(_mm_loadu_si128(p3), mask));
            offset += 64;
        }
        while offset + 16 <= len {
            let p = ptr.add(offset) as *mut _;
            _mm_storeu_si128(p, _mm_or_si128(_mm_loadu_si128(p), mask));
            offset += 16;
        }
    }
    for pixel in buffer[offset..].as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
}

struct RenderWorker {
    signal: Arc<RenderSignal>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Drop for RenderWorker {
    fn drop(&mut self) {
        {
            let mut state = self
                .signal
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.closed = true;
            self.signal.changed.notify_one();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
impl RenderWorker {
    fn start(
        handle: Handle,
        signal: Arc<RenderSignal>,
        shared: Arc<Mutex<Playback>>,
        events: FrameEvents,
    ) -> Result<Self> {
        let handle = handle as usize;
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let thread_signal = signal.clone();
        let thread = thread::spawn(move || {
            // The render thread only calls mpv_render_* APIs. Core commands and
            // properties on this same thread can stall or deadlock libmpv.
            let result = (|| -> Result<()> {
                unsafe {
                    let api = Api::load()?;
                    let mut render = std::ptr::null_mut();
                    let mut create = [
                        Param {
                            kind: 1,
                            data: c"sw".as_ptr() as _,
                        },
                        Param {
                            kind: 0,
                            data: std::ptr::null_mut(),
                        },
                    ];
                    ensure!(
                        (api.render_create)(&mut render, handle as Handle, create.as_mut_ptr())
                            >= 0,
                        "libmpv 软件帧接口初始化失败"
                    );
                    struct Owner<'a> {
                        api: &'a Api,
                        render: Handle,
                    }
                    impl Drop for Owner<'_> {
                        fn drop(&mut self) {
                            unsafe {
                                (self.api.update_callback)(self.render, None, std::ptr::null_mut());
                                (self.api.render_free)(self.render);
                            }
                        }
                    }
                    let _owner = Owner { api: &api, render };
                    (api.update_callback)(
                        render,
                        Some(wake_render),
                        Arc::as_ptr(&thread_signal) as *mut _,
                    );
                    let _ = ready_tx.send(Ok(()));
                    loop {
                        let (target, source, generation, dirty) = {
                            let mut state = thread_signal
                                .state
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                            while !state.pending && !state.dirty && !state.closed {
                                state = thread_signal.changed.wait(state).unwrap();
                            }
                            if state.closed {
                                break;
                            }
                            let next = (state.target, state.source, state.generation, state.dirty);
                            state.pending = false;
                            state.dirty = false;
                            next
                        };
                        let updates = (api.update)(render);
                        let Some((width, height)) = render_dimensions(target, source) else {
                            // Acknowledge hidden frames without allocating pixels.
                            // Otherwise mpv can wait for its embedding application.
                            if updates & 1 != 0 {
                                let mut skip = 1i32;
                                let mut block = 0i32;
                                let mut params = [
                                    Param {
                                        kind: 13,
                                        data: &mut skip as *mut _ as _,
                                    },
                                    Param {
                                        kind: 12,
                                        data: &mut block as *mut _ as _,
                                    },
                                    Param {
                                        kind: 0,
                                        data: std::ptr::null_mut(),
                                    },
                                ];
                                (api.render)(render, params.as_mut_ptr());
                            }
                            clear_frame(&shared, &events);
                            continue;
                        };
                        if updates & 1 == 0 && !dirty {
                            continue;
                        }
                        let started = Instant::now();
                        let mut dimensions = [width as i32, height as i32];
                        let mut stride = width as usize * 4;
                        let mut block = 0i32;
                        // Write directly into the immutable image's eventual owner
                        // without zero-filling 8-15 MiB that libmpv immediately overwrites.
                        let byte_len = stride * height as usize;
                        let mut buffer: Vec<u8> = Vec::with_capacity(byte_len);
                        ensure!(
                            (buffer.as_ptr() as usize).is_multiple_of(4),
                            "视频帧像素未对齐"
                        );
                        let mut params = [
                            Param {
                                kind: 17,
                                data: dimensions.as_mut_ptr() as _,
                            },
                            Param {
                                kind: 18,
                                data: c"bgr0".as_ptr() as _,
                            },
                            Param {
                                kind: 19,
                                data: &mut stride as *mut _ as _,
                            },
                            Param {
                                kind: 20,
                                data: buffer.as_mut_ptr() as _,
                            },
                            Param {
                                kind: 12,
                                data: &mut block as *mut _ as _,
                            },
                            Param {
                                kind: 0,
                                data: std::ptr::null_mut(),
                            },
                        ];
                        let status = (api.render)(render, params.as_mut_ptr());
                        ensure!(status >= 0, "视频帧渲染失败 ({status})");
                        // Safety: MPV_RENDER_PARAM_SW_POINTER overwrites all `stride * height`
                        // bytes on success, and `fill_opaque_alpha` sets every 4th padding byte.
                        buffer.set_len(byte_len);
                        // libmpv's bgr0 padding byte is undefined. The GPUI
                        // video surface is opaque, including any letterboxing.
                        fill_opaque_alpha(&mut buffer);
                        let image = image::RgbaImage::from_raw(width, height, buffer)
                            .context("视频帧大小")?;
                        let image =
                            Arc::new(gpui::RenderImage::new(vec![image::Frame::new(image)]));
                        let current = thread_signal
                            .state
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        // A late render from a stopped or replaced file must never
                        // publish on top of the new media or a hidden surface.
                        if current.generation != generation || current.target != target {
                            continue;
                        }
                        let mut state = shared
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        state.frame = Some(image);
                        state.frame_width = width;
                        state.frame_height = height;
                        state.render_stats.rendered_frames += 1;
                        state.render_stats.pixel_format = "bgr0".into();
                        state.render_stats.render_microseconds +=
                            started.elapsed().as_micros() as u64;
                        state.render_stats.allocated_bytes +=
                            u64::from(width) * u64::from(height) * 4;
                        state.frame_revision = events.revision() + 1;
                        events.publish();
                    }
                    Ok(())
                }
            })();
            if let Err(error) = result {
                let message = error.to_string();
                let _ = ready_tx.send(Err(message.clone()));
                shared
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .error = message;
                clear_frame(&shared, &events);
                events.publish();
            }
        });
        let owner = Self {
            signal,
            thread: Some(thread),
        };
        ready_rx
            .recv()
            .context("视频渲染线程未启动")?
            .map_err(anyhow::Error::msg)?;
        Ok(owner)
    }
}
unsafe fn set_native(api: &Api, handle: Handle, key: &str, value: &str) -> Result<()> {
    let status = unsafe {
        (api.set)(
            handle,
            CString::new(key)?.as_ptr(),
            CString::new(value)?.as_ptr(),
        )
    };
    ensure!(status >= 0, "播放器设置失败：{key} ({status})");
    Ok(())
}
unsafe fn clear_native_sentence_repeat(api: &Api, handle: Handle) -> Result<()> {
    let mut first_error = None;
    for (key, value) in [
        ("ab-loop-a", "no"),
        ("ab-loop-b", "no"),
        ("ab-loop-count", "inf"),
        ("end", "none"),
    ] {
        if let Err(error) = unsafe { set_native(api, handle, key, value) } {
            first_error.get_or_insert(error);
        }
    }
    if let Some(error) = first_error {
        return Err(error);
    }
    Ok(())
}
unsafe fn native_path(api: &Api, handle: Handle) -> String {
    let mut node: Node = unsafe { std::mem::zeroed() };
    if unsafe { (api.property)(handle, c"path".as_ptr(), 6, &mut node as *mut _ as _) } < 0 {
        return String::new();
    }
    let path = unsafe { node_json(&node) }
        .as_str()
        .unwrap_or("")
        .to_owned();
    unsafe { (api.node_free)(&mut node) };
    path
}
/// mpv removes the extended-length prefix from Windows paths reported by its
/// path property. Only accept aliases of the same drive or UNC path.
fn matches_native_path(requested: &str, native: &str) -> bool {
    #[cfg(windows)]
    {
        requested == native
            || is_windows_path_alias(requested, native)
            || is_windows_path_alias(native, requested)
    }
    #[cfg(not(windows))]
    {
        requested == native
    }
}

#[cfg(windows)]
fn is_windows_path_alias(extended: &str, ordinary: &str) -> bool {
    if let Some(unc) = extended.strip_prefix(r"\\?\UNC\") {
        return unc.split_once('\\').is_some_and(|(server, rest)| {
            !server.is_empty() && !rest.is_empty() && ordinary.strip_prefix(r"\\") == Some(unc)
        });
    }
    extended.strip_prefix(r"\\?\").is_some_and(|drive| {
        drive
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
            && drive.as_bytes().get(1..3) == Some(b":\\")
            && drive == ordinary
    })
}

unsafe fn prepare_sentence_repeat(
    api: &Api,
    handle: Handle,
    state: &mut SentenceRepeat,
) -> Result<()> {
    unsafe {
        ensure!(
            matches_native_path(&state.path, &native_path(api, handle)),
            "当前视频已切换，请重新选择字幕句"
        );
        let mut duration = 0.;
        if (api.property)(
            handle,
            c"duration".as_ptr(),
            5,
            &mut duration as *mut _ as _,
        ) >= 0
            && duration > 0.
        {
            state.end = state.end.min(duration);
            ensure!(state.start < state.end, "字幕时间超出视频范围");
        }
    }
    Ok(())
}
unsafe fn start_sentence_repeat(
    api: &Api,
    handle: Handle,
    state: SentenceRepeat,
) -> Result<RunningSentenceRepeat> {
    let audio_only;
    unsafe {
        let mut tracks: Node = std::mem::zeroed();
        audio_only = if (api.property)(
            handle,
            c"track-list".as_ptr(),
            6,
            &mut tracks as *mut _ as _,
        ) >= 0
        {
            let has_video = node_json(&tracks).as_array().is_some_and(|items| {
                items
                    .iter()
                    .any(|track| track["type"] == "video" && track["selected"] == true)
            });
            (api.node_free)(&mut tracks);
            !has_video
        } else {
            false
        };
        set_native(api, handle, "pause", "yes")?;
        clear_native_sentence_repeat(api, handle)?;
        // libmpv counts seek-backs, so three total plays require two loops.
        // Its native end boundary pauses the last play precisely, even when a
        // short sentence finishes between worker/UI snapshots.
        if let Some(total) = state.total_plays {
            set_native(api, handle, "end", &state.end.to_string())?;
            set_native(api, handle, "ab-loop-count", &(total - 1).to_string())?;
        }
        set_native(api, handle, "loop-file", "no")?;
        set_native(api, handle, "ab-loop-a", &state.start.to_string())?;
        set_native(api, handle, "ab-loop-b", &state.end.to_string())?;
        let position = CString::new(state.start.to_string())?;
        let command = [
            c"seek".as_ptr(),
            position.as_ptr(),
            c"absolute+exact".as_ptr(),
            std::ptr::null(),
        ];
        ensure!(
            (api.command)(handle, command.as_ptr()) >= 0,
            "无法定位字幕句"
        );
        set_native(api, handle, "pause", "no")?;
    }
    Ok(RunningSentenceRepeat {
        state,
        initial_seek_seen: false,
        armed: false,
        pending_seek: None,
        audio_only,
    })
}
unsafe fn seek_running_sentence_repeat(
    api: &Api,
    handle: Handle,
    repeat: &mut RunningSentenceRepeat,
    time: f64,
) -> Result<()> {
    unsafe {
        let target = sentence_seek_target(repeat.state.start, repeat.state.end, time)?;
        let mut remaining = -1i64;
        let mut paused = 1;
        let mut eof = 0;
        (api.property)(
            handle,
            c"remaining-ab-loops".as_ptr(),
            4,
            &mut remaining as *mut _ as _,
        );
        ensure!(
            (api.property)(handle, c"pause".as_ptr(), 3, &mut paused as *mut _ as _) >= 0,
            "无法读取当前播放状态"
        );
        (api.property)(handle, c"eof-reached".as_ptr(), 3, &mut eof as *mut _ as _);
        // Completion can precede the worker's next event poll. Do not revive a
        // completed request merely because its published flag has not caught up.
        if repeat.armed && remaining == 0 && eof != 0 && paused != 0 {
            return Ok(());
        }
        let current_play = if let Some(total) = repeat
            .state
            .total_plays
            .filter(|_| repeat.armed && remaining >= 0)
        {
            total.saturating_sub(remaining as u32).max(1).min(total)
        } else {
            repeat.state.current_play
        };
        let paused = repeat
            .pending_seek
            .as_ref()
            .map_or(paused != 0, |s| s.paused);
        // A queued native AB wrap can race an exact audio seek and subtract a
        // whole sentence from its target. Disable boundaries while decoding the
        // target; rearm only after it settles and playback is requested.
        if repeat.audio_only {
            set_native(api, handle, "pause", "yes")?;
            clear_native_sentence_repeat(api, handle)?;
        }
        let position = CString::new(target.to_string())?;
        let command = [
            c"seek".as_ptr(),
            position.as_ptr(),
            c"absolute+exact".as_ptr(),
            std::ptr::null(),
        ];
        ensure!(
            (api.command)(handle, command.as_ptr()) >= 0,
            "无法定位当前字幕句"
        );
        repeat.state.current_play = current_play;
        repeat.initial_seek_seen = false;
        repeat.armed = false;
        if repeat.audio_only {
            repeat.pending_seek = Some(PendingSentenceSeek { target, paused });
        } else {
            // Video uses its frame clock and retains the established native
            // boundaries while seeking. The audio decoder needs the deferred
            // rearm above to avoid consuming an AB iteration while paused.
            let remaining = repeat
                .state
                .total_plays
                .map(|total| (total - current_play).to_string())
                .unwrap_or_else(|| "inf".into());
            set_native(api, handle, "ab-loop-count", &remaining)?;
            set_native(api, handle, "pause", if paused { "yes" } else { "no" })?;
        }
    }
    Ok(())
}
fn worker(
    rx: mpsc::Receiver<Message>,
    shared: Arc<Mutex<Playback>>,
    audio_device: bool,
    render_signal: Arc<RenderSignal>,
    frame_events: FrameEvents,
    core_wake: Arc<CoreWake>,
) -> Result<()> {
    unsafe {
        let api = Api::load()?;
        let handle = (api.create)();
        ensure!(!handle.is_null(), "无法创建播放器");
        let _owned = ContextOwner { api: &api, handle };
        for (k, v) in [
            ("vo", "libmpv"),
            ("hwdec", "auto-copy"),
            ("hwdec-software-fallback", "yes"),
            // Keep sharp Lanczos scaling with zimg SIMD fast path enabled
            // (instead of `profile=sw-fast`, which forces blurry bilinear scaling).
            ("sws-scaler", "lanczos"),
            ("sws-fast", "no"),
            ("zimg-scaler", "lanczos"),
            ("zimg-dither", "ordered"),
            ("zimg-fast", "yes"),
            // Paired with MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME = 0 so libmpv
            // wakes RenderWorker at the target display timestamp instead of up
            // to 50 ms early.
            ("video-timing-offset", "0"),
            ("terminal", "no"),
            ("idle", "yes"),
            ("keep-open", "yes"),
            ("pause", "yes"),
            // GPUI draws the primary text subtitle; keep decoding for sub-text.
            ("sub-visibility", "no"),
        ] {
            (api.option)(handle, CString::new(k)?.as_ptr(), CString::new(v)?.as_ptr());
        }
        if !audio_device {
            // The null sink's default 200ms buffer shifts paused time-pos and
            // prevents precise seek confirmation. Keep its clock near the
            // decoded position; a smaller outburst also works with 8kHz WAV.
            // Physical audio devices retain their normal buffering.
            for (key, value) in [
                ("ao", "null"),
                ("ao-null-buffer", "0.02"),
                ("ao-null-outburst", "64"),
            ] {
                ensure!(
                    (api.option)(
                        handle,
                        CString::new(key)?.as_ptr(),
                        CString::new(value)?.as_ptr()
                    ) >= 0,
                    "无声播放器设置失败：{key}"
                );
            }
        }
        ensure!((api.initialize)(handle) >= 0, "libmpv 初始化失败");
        (api.wakeup_callback)(handle, Some(wake_core), Arc::as_ptr(&core_wake) as *mut _);
        let _renderer = RenderWorker::start(
            handle,
            render_signal.clone(),
            shared.clone(),
            frame_events.clone(),
        )?;
        shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .initialized = true;
        let mut last_sample = Instant::now() - Duration::from_secs(1);
        let mut video_ready = false;
        let mut requested_path: Option<String> = None;
        let mut subtitle_is_bitmap = false;
        let mut subtitles_visible = true;
        let mut sentence_repeat: Option<RunningSentenceRepeat> = None;
        loop {
            match rx.recv_timeout(Duration::from_millis(25)) {
                Ok(Message::Wake) => {
                    core_wake.pending.store(false, Ordering::Release);
                }
                Ok(Message::Close) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Ok(Message::Command(args)) => {
                    if matches!(args.first().map(String::as_str), Some("loadfile" | "stop")) {
                        video_ready = false;
                        render_signal.source((0, 0), true);
                        clear_frame(&shared, &frame_events);
                    }
                    let cancels_repeat = matches!(
                        args.first().map(String::as_str),
                        Some("loadfile" | "stop" | "seek")
                    ) || sentence_repeat
                        .as_ref()
                        .is_some_and(|repeat| repeat.state.finished)
                        && args.first().is_some_and(|arg| arg == "cycle")
                        && args.get(1).is_some_and(|arg| arg == "pause");
                    if cancels_repeat && sentence_repeat.take().is_some() {
                        clear_native_sentence_repeat(&api, handle)?;
                        shared
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .sentence_repeat = None;
                    }
                    let strings = args
                        .iter()
                        .map(|s| CString::new(s.as_str()))
                        .collect::<std::result::Result<Vec<_>, _>>()?;
                    let mut pointers = strings.iter().map(|s| s.as_ptr()).collect::<Vec<_>>();
                    pointers.push(std::ptr::null());
                    let status = (api.command)(handle, pointers.as_ptr());
                    if status < 0 {
                        shared
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .error = format!("播放命令失败 ({status})");
                    } else if args.first().is_some_and(|arg| arg == "stop") {
                        requested_path = None;
                    } else if args.first().is_some_and(|arg| arg == "loadfile")
                        && args.get(2).is_none_or(|mode| mode == "replace")
                    {
                        requested_path = args.get(1).cloned();
                    }
                }
                Ok(Message::Set(key, value)) => {
                    if key == "pause"
                        && value == "no"
                        && sentence_repeat
                            .as_ref()
                            .is_some_and(|repeat| repeat.state.finished)
                    {
                        sentence_repeat = None;
                        shared
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .sentence_repeat = None;
                    }
                    let defer_resume = key == "pause"
                        && sentence_repeat
                            .as_mut()
                            .and_then(|r| r.pending_seek.as_mut())
                            .is_some_and(|seek| {
                                seek.paused = value != "no";
                                !seek.paused
                            });
                    let status = if defer_resume {
                        0
                    } else {
                        (api.set)(
                            handle,
                            CString::new(key)?.as_ptr(),
                            CString::new(value)?.as_ptr(),
                        )
                    };
                    if status < 0 {
                        shared
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .error = format!("播放器设置失败：{status}");
                    }
                }
                Ok(Message::Subtitles(visible)) => {
                    subtitles_visible = visible;
                    let main = if visible && subtitle_is_bitmap {
                        c"yes"
                    } else {
                        c"no"
                    };
                    ensure!(
                        (api.set)(handle, c"sub-visibility".as_ptr(), main.as_ptr()) >= 0,
                        "无法切换主字幕显示"
                    );
                    ensure!(
                        (api.set)(
                            handle,
                            c"secondary-sub-visibility".as_ptr(),
                            if visible {
                                c"yes".as_ptr()
                            } else {
                                c"no".as_ptr()
                            }
                        ) >= 0,
                        "无法切换第二字幕显示"
                    );
                }
                Ok(Message::RepeatSentence(mut state)) => {
                    if let Err(error) = prepare_sentence_repeat(&api, handle, &mut state) {
                        shared
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .error = error.to_string();
                    } else {
                        match start_sentence_repeat(&api, handle, state) {
                            Ok(repeat) => {
                                let mut shared = shared
                                    .lock()
                                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                                shared.error.clear();
                                shared.sentence_repeat = Some(repeat.state.clone());
                                sentence_repeat = Some(repeat);
                            }
                            Err(error) => {
                                // Installing native options can fail midway (for example on
                                // an incompatible libmpv). Never leave a stale end boundary.
                                let _ = clear_native_sentence_repeat(&api, handle);
                                sentence_repeat = None;
                                let mut shared = shared
                                    .lock()
                                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                                shared.sentence_repeat = None;
                                shared.error = error.to_string();
                            }
                        }
                    }
                }
                Ok(Message::ClearSentenceRepeat) => {
                    if sentence_repeat.take().is_some() {
                        clear_native_sentence_repeat(&api, handle)?;
                        shared
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .sentence_repeat = None;
                    }
                }
                Ok(Message::SeekSentenceRepeat {
                    path,
                    request_id,
                    time,
                }) => {
                    if let Some(repeat) = sentence_repeat.as_mut().filter(|repeat| {
                        !repeat.state.finished
                            && repeat.state.request_id == request_id
                            && matches_native_path(&repeat.state.path, &path)
                            && matches_native_path(&path, &native_path(&api, handle))
                    }) && let Err(error) =
                        seek_running_sentence_repeat(&api, handle, repeat, time)
                    {
                        shared
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .error = error.to_string();
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            for _ in 0..32 {
                let event = (api.wait_event)(handle, 0.);
                if event.is_null() || (*event).id == 0 {
                    break;
                }
                if (*event).id == 8 {
                    let mut state = shared
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    state.error.clear();
                    state.load_revision = state.load_revision.wrapping_add(1);
                    drop(state);
                    video_ready = true;
                    last_sample = Instant::now() - Duration::from_secs(1);
                } else if (*event).id == 7 && !(*event).data.is_null() {
                    let end = &*((*event).data as *const EndFile);
                    if end.reason == 4 {
                        video_ready = false;
                        render_signal.source((0, 0), true);
                        if sentence_repeat.take().is_some() {
                            clear_native_sentence_repeat(&api, handle)?;
                        }
                        let message =
                            CStr::from_ptr((api.error_string)(end.error)).to_string_lossy();
                        let mut state = shared
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        state.error = format!("无法播放媒体：{message}");
                        state.frame = None;
                        state.frame_width = 0;
                        state.frame_height = 0;
                        state.frame_revision = frame_events.revision() + 1;
                        frame_events.publish();
                        state.paused = true;
                        state.sentence_repeat = None;
                    }
                }
                if let Some(repeat) = sentence_repeat.as_mut().filter(|r| !r.state.finished) {
                    if (*event).id == 20 {
                        if repeat.initial_seek_seen {
                            if repeat.state.total_plays.is_none() {
                                repeat.state.current_play =
                                    repeat.state.current_play.saturating_add(1);
                            }
                        } else {
                            repeat.initial_seek_seen = true;
                        }
                    } else if (*event).id == 21
                        && repeat.initial_seek_seen
                        && repeat.pending_seek.is_none()
                    {
                        repeat.armed = true;
                    }
                }
            }
            if let Some(repeat) = sentence_repeat.as_mut().filter(|r| !r.state.finished) {
                if let Some(seek) = repeat.pending_seek.as_ref().filter(|s| !s.paused) {
                    let mut seeking = 1;
                    let mut position = -1.;
                    (api.property)(handle, c"seeking".as_ptr(), 3, &mut seeking as *mut _ as _);
                    (api.property)(
                        handle,
                        c"time-pos".as_ptr(),
                        5,
                        &mut position as *mut _ as _,
                    );
                    if repeat.initial_seek_seen
                        && seeking == 0
                        && (position - seek.target).abs() < 0.03
                    {
                        if let Some(total) = repeat.state.total_plays {
                            set_native(&api, handle, "end", &repeat.state.end.to_string())?;
                            set_native(
                                &api,
                                handle,
                                "ab-loop-count",
                                &(total - repeat.state.current_play).to_string(),
                            )?;
                        }
                        set_native(&api, handle, "ab-loop-a", &repeat.state.start.to_string())?;
                        set_native(&api, handle, "ab-loop-b", &repeat.state.end.to_string())?;
                        repeat.pending_seek = None;
                        repeat.armed = true;
                        set_native(&api, handle, "pause", "no")?;
                    }
                }
                let mut remaining = -1i64;
                let mut paused = 0;
                let mut eof = 0;
                (api.property)(
                    handle,
                    c"remaining-ab-loops".as_ptr(),
                    4,
                    &mut remaining as *mut _ as _,
                );
                (api.property)(handle, c"pause".as_ptr(), 3, &mut paused as *mut _ as _);
                (api.property)(handle, c"eof-reached".as_ptr(), 3, &mut eof as *mut _ as _);
                if let Some(total) = repeat.state.total_plays {
                    if repeat.armed && remaining >= 0 {
                        repeat.state.current_play =
                            total.saturating_sub(remaining as u32).max(1).min(total);
                    }
                    if repeat.armed && remaining == 0 && eof != 0 && paused != 0 {
                        clear_native_sentence_repeat(&api, handle)?;
                        repeat.state.finished = true;
                        repeat.state.current_play = total;
                    }
                }
            }
            {
                let finished = sentence_repeat
                    .as_ref()
                    .is_some_and(|repeat| repeat.state.finished);
                let mut position = 0.;
                let has_position = finished
                    && (api.property)(
                        handle,
                        c"time-pos".as_ptr(),
                        5,
                        &mut position as *mut _ as _,
                    ) >= 0;
                let mut state = shared
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                state.sentence_repeat = sentence_repeat.as_ref().map(|repeat| repeat.state.clone());
                if finished {
                    if has_position {
                        state.position = position;
                    }
                    state.paused = true;
                    state.eof = false;
                }
            }
            if last_sample.elapsed() >= Duration::from_millis(100) {
                last_sample = Instant::now();
                let mut pos = 0.;
                let mut duration = 0.;
                let mut paused = 1;
                let mut eof = 0;
                (api.property)(handle, c"time-pos".as_ptr(), 5, &mut pos as *mut _ as _);
                (api.property)(
                    handle,
                    c"duration".as_ptr(),
                    5,
                    &mut duration as *mut _ as _,
                );
                (api.property)(handle, c"pause".as_ptr(), 3, &mut paused as *mut _ as _);
                (api.property)(handle, c"eof-reached".as_ptr(), 3, &mut eof as *mut _ as _);
                let mut node: Node = std::mem::zeroed();
                let mut tracks = vec![];
                if (api.property)(handle, c"track-list".as_ptr(), 6, &mut node as *mut _ as _) >= 0
                {
                    tracks = node_json(&node).as_array().cloned().unwrap_or_default();
                    (api.node_free)(&mut node);
                }
                let mut sid = 0i64;
                (api.property)(handle, c"sid".as_ptr(), 4, &mut sid as *mut _ as _);
                let bitmap = tracks.iter().any(|track| {
                    track["type"] == "sub"
                        && track["id"].as_i64() == Some(sid)
                        && matches!(
                            track["codec"].as_str(),
                            Some("dvd_subtitle" | "dvb_subtitle" | "hdmv_pgs_subtitle" | "xsub")
                        )
                });
                if bitmap != subtitle_is_bitmap {
                    // Bitmap subtitles have no sub-text; mpv must draw those.
                    let status = (api.set)(
                        handle,
                        c"sub-visibility".as_ptr(),
                        if bitmap && subtitles_visible {
                            c"yes".as_ptr()
                        } else {
                            c"no".as_ptr()
                        },
                    );
                    ensure!(status >= 0, "无法设置字幕显示方式 ({status})");
                    subtitle_is_bitmap = bitmap;
                }
                let mut media_path = native_path(&api, handle);
                let mut range_request_id = 0u64;
                {
                    let mut title_node: Node = std::mem::zeroed();
                    if (api.property)(
                        handle,
                        c"media-title".as_ptr(),
                        6,
                        &mut title_node as *mut _ as _,
                    ) >= 0
                    {
                        let title = node_json(&title_node);
                        if let Some(value) = title
                            .as_str()
                            .and_then(|value| value.strip_prefix(RANGE_TITLE_PREFIX))
                        {
                            range_request_id = value.trim().parse::<u64>().unwrap_or(0);
                        }
                        (api.node_free)(&mut title_node);
                    }
                    if range_request_id == 0 {
                        let mut forced: Node = std::mem::zeroed();
                        if (api.property)(
                            handle,
                            c"force-media-title".as_ptr(),
                            6,
                            &mut forced as *mut _ as _,
                        ) >= 0
                        {
                            let value = node_json(&forced);
                            if let Some(value) = value
                                .as_str()
                                .and_then(|value| value.strip_prefix(RANGE_TITLE_PREFIX))
                            {
                                range_request_id = value.trim().parse::<u64>().unwrap_or(0);
                            }
                            (api.node_free)(&mut forced);
                        }
                    }
                }
                // Preserve the caller's path identity once mpv confirms the
                // equivalent path. Session and frame guards use that identity.
                if let Some(requested) = &requested_path
                    && media_path != *requested
                    && matches_native_path(requested, &media_path)
                {
                    media_path.clone_from(requested);
                }
                if sentence_repeat
                    .as_ref()
                    .is_some_and(|repeat| !matches_native_path(&repeat.state.path, &media_path))
                {
                    clear_native_sentence_repeat(&api, handle)?;
                    sentence_repeat = None;
                }
                let mut subtitle = String::new();
                if (api.property)(handle, c"sub-text".as_ptr(), 6, &mut node as *mut _ as _) >= 0 {
                    subtitle = node_json(&node).as_str().unwrap_or("").into();
                    (api.node_free)(&mut node);
                }
                let natural_eof = eof != 0 && sentence_repeat.is_none();
                let mut width = 0i64;
                let mut height = 0i64;
                if video_ready && !natural_eof {
                    (api.property)(handle, c"dwidth".as_ptr(), 4, &mut width as *mut _ as _);
                    (api.property)(handle, c"dheight".as_ptr(), 4, &mut height as *mut _ as _);
                }
                render_signal.source((width.max(0) as u32, height.max(0) as u32), false);
                if natural_eof || media_path.is_empty() {
                    clear_frame(&shared, &frame_events);
                }
                let mut decoder = Node {
                    data: NodeData { integer: 0 },
                    format: 0,
                };
                let decoder = if (api.property)(
                    handle,
                    c"hwdec-current".as_ptr(),
                    6,
                    &mut decoder as *mut _ as _,
                ) >= 0
                {
                    let value = node_json(&decoder).as_str().unwrap_or("no").to_owned();
                    (api.node_free)(&mut decoder);
                    value
                } else {
                    "no".into()
                };
                let mut main_visible = 0;
                let mut second_visible = 0;
                (api.property)(
                    handle,
                    c"sub-visibility".as_ptr(),
                    3,
                    &mut main_visible as *mut _ as _,
                );
                (api.property)(
                    handle,
                    c"secondary-sub-visibility".as_ptr(),
                    3,
                    &mut second_visible as *mut _ as _,
                );
                // Never call libmpv with Playback locked: the VO callback and
                // renderer may need this mutex while core property calls wait.
                let mut s = shared
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                s.render_stats.decoder = decoder;
                s.position = pos;
                s.duration = duration;
                s.paused = paused != 0;
                s.range_request_id = range_request_id;
                s.eof = eof != 0
                    && !sentence_repeat
                        .as_ref()
                        .is_some_and(|repeat| repeat.state.finished);
                s.path = media_path;
                s.tracks = tracks;
                s.subtitle = subtitle;
                s.subtitle_is_bitmap = subtitle_is_bitmap;
                s.sentence_repeat = sentence_repeat.as_ref().map(|repeat| repeat.state.clone());
                s.primary_subtitles_visible = main_visible != 0;
                s.secondary_subtitles_visible = second_visible != 0;
                if s.path.is_empty() {
                    s.subtitle.clear();
                    s.tracks.clear();
                    s.position = 0.;
                    s.duration = 0.;
                    s.paused = true;
                    s.eof = false;
                    s.range_request_id = 0;
                }
            }
        }
        Ok(())
    }
}
