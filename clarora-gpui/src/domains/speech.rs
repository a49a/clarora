//! Speech commands own their action effects and execution.
use super::*;
use std::path::PathBuf;

struct ClipboardImageGuard(PathBuf);
impl Drop for ClipboardImageGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

enum ClipboardSource {
    Bytes(Vec<u8>),
    Path(PathBuf),
}

fn supported_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["png", "jpg", "jpeg", "webp", "tif", "tiff", "bmp", "gif"]
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
}

/// GPUI may expose Windows `CF_HDROP` files as one concatenated string and
/// macOS can prefer text over an image entry. Accept single paths, line/NUL
/// lists, and path-shaped fragments without trusting arbitrary clipboard text.
fn clipboard_image_paths(text: &str) -> Vec<PathBuf> {
    let trimmed = text.trim();
    let mut paths = Vec::new();
    if !trimmed.is_empty() {
        paths.push(PathBuf::from(trimmed));
    }
    for line in text.split(['\n', '\r', '\0']) {
        let line = line.trim().trim_matches('"');
        if !line.is_empty() && !paths.iter().any(|path| path.as_os_str() == line) {
            paths.push(PathBuf::from(line));
        }
    }
    let pattern = regex::Regex::new(
        r#"(?i)(?:[A-Za-z]:\\|/)[^\r\n\x00]*?\.(?:png|jpe?g|webp|tiff?|bmp|gif)"#,
    )
    .expect("clipboard path regex");
    for found in pattern.find_iter(text) {
        let candidate = PathBuf::from(found.as_str().trim_matches('"'));
        if !paths.iter().any(|path| path == &candidate) {
            paths.push(candidate);
        }
    }
    paths
}

#[cfg(target_os = "macos")]
fn native_clipboard_image() -> Option<Vec<u8>> {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypePNG, NSPasteboardTypeTIFF};
    let board = NSPasteboard::generalPasteboard();
    for kind in [unsafe { NSPasteboardTypePNG }, unsafe {
        NSPasteboardTypeTIFF
    }] {
        if let Some(data) = board.dataForType(kind) {
            if data.length() == 0 || data.length() > 30 * 1024 * 1024 {
                continue;
            }
            let bytes = data.to_vec();
            if !bytes.is_empty() {
                return Some(bytes);
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn native_clipboard_paths() -> Vec<PathBuf> {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeFileURL};
    use objc2_foundation::{NSString, NSURL};
    let board = NSPasteboard::generalPasteboard();
    let Some(data) = board.dataForType(unsafe { NSPasteboardTypeFileURL }) else {
        return Vec::new();
    };
    let Some(text) = String::from_utf8(data.to_vec()).ok() else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let string = NSString::from_str(line.trim());
            let url = NSURL::URLWithString(&string)?;
            // Finder uses reference URLs (`/.file/id=...`); resolving
            // symlinks/producing the file-path URL yields the real path.
            let resolved = url
                .filePathURL()
                .or_else(|| url.URLByResolvingSymlinksInPath())?;
            let path = resolved.path()?;
            Some(PathBuf::from(path.to_string()))
        })
        .collect()
}

#[cfg(windows)]
struct ClipboardGuard;
#[cfg(windows)]
impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::System::DataExchange::CloseClipboard() };
    }
}

#[cfg(windows)]
fn open_clipboard() -> Option<ClipboardGuard> {
    let opened =
        unsafe { windows_sys::Win32::System::DataExchange::OpenClipboard(std::ptr::null_mut()) };
    (opened != 0).then_some(ClipboardGuard)
}

#[cfg(windows)]
fn native_clipboard_paths() -> Vec<PathBuf> {
    use windows_sys::Win32::System::{
        DataExchange::GetClipboardData,
        Memory::{GlobalLock, GlobalSize, GlobalUnlock},
    };
    const CF_HDROP: u32 = 15;
    let _guard = match open_clipboard() {
        Some(guard) => guard,
        None => return Vec::new(),
    };
    let handle = unsafe { GetClipboardData(CF_HDROP) };
    if handle.is_null() {
        return Vec::new();
    }
    let size = unsafe { GlobalSize(handle) };
    if size < 20 {
        return Vec::new();
    }
    let pointer = unsafe { GlobalLock(handle) };
    if pointer.is_null() {
        return Vec::new();
    }
    let bytes = unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size) };
    let mut paths = Vec::new();
    let offset = u32::from_le_bytes(bytes[0..4].try_into().unwrap_or([0; 4])) as usize;
    let wide = u32::from_le_bytes(bytes[16..20].try_into().unwrap_or([0; 4])) != 0;
    if offset < bytes.len() {
        let body = &bytes[offset..];
        if wide {
            let units: Vec<u16> = body
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            let text = String::from_utf16_lossy(&units);
            for part in text.split('\0') {
                if !part.is_empty() {
                    paths.push(PathBuf::from(part));
                }
            }
        } else {
            let text = String::from_utf8_lossy(body);
            for part in text.split('\0') {
                if !part.is_empty() {
                    paths.push(PathBuf::from(part));
                }
            }
        }
    }
    unsafe { GlobalUnlock(handle) };
    paths
}

#[cfg(windows)]
fn native_clipboard_image() -> Option<Vec<u8>> {
    use windows_sys::Win32::System::{
        DataExchange::GetClipboardData,
        Memory::{GlobalLock, GlobalSize, GlobalUnlock},
    };
    let _guard = open_clipboard()?;
    for format in [17u32, 8u32] {
        let handle = unsafe { GetClipboardData(format) };
        if handle.is_null() {
            continue;
        }
        let size = unsafe { GlobalSize(handle) };
        if !(40..=30 * 1024 * 1024).contains(&size) {
            continue;
        }
        let pointer = unsafe { GlobalLock(handle) };
        if pointer.is_null() {
            continue;
        }
        let dib = unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size) };
        let bmp = dib_to_bmp(dib);
        unsafe { GlobalUnlock(handle) };
        if bmp.is_some() {
            return bmp;
        }
    }
    None
}

#[cfg(windows)]
fn dib_to_bmp(dib: &[u8]) -> Option<Vec<u8>> {
    if dib.len() < 40 {
        return None;
    }
    let header = u32::from_le_bytes(dib[0..4].try_into().ok()?) as usize;
    let bits = u16::from_le_bytes(dib[14..16].try_into().ok()?) as u32;
    let colors = u32::from_le_bytes(dib[32..36].try_into().ok()?) as usize;
    let palette = if header >= 40 && bits <= 8 {
        let count = if colors == 0 {
            1usize << bits.min(8)
        } else {
            colors
        };
        count.saturating_mul(4)
    } else {
        0
    };
    let offset = 14usize.saturating_add(header).saturating_add(palette);
    let size = 14usize.checked_add(dib.len())?;
    if offset > size {
        return None;
    }
    let mut bmp = Vec::with_capacity(size);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&(size as u32).to_le_bytes());
    bmp.extend_from_slice(&[0, 0, 0, 0]);
    bmp.extend_from_slice(&(offset as u32).to_le_bytes());
    bmp.extend_from_slice(dib);
    (bmp.len() <= 30 * 1024 * 1024).then_some(bmp)
}

#[cfg(not(any(target_os = "macos", windows)))]
fn native_clipboard_image() -> Option<Vec<u8>> {
    None
}

#[cfg(not(any(target_os = "macos", windows)))]
fn native_clipboard_paths() -> Vec<PathBuf> {
    Vec::new()
}

pub(super) enum Command {
    Score,
    Record,
    StopRecord,
    PasteOcrImage,
    OcrDelete(String),
    TtsDownload,
    TtsGenerate,
    TtsVoice(i32),
    TtsSpeed(f32),
    TtsPlay,
    GroupCheck,
    Delete,
}
impl Command {
    pub(super) fn effects(&self, _app: &AppView) -> Effects {
        Effects::default()
    }
    pub(super) fn execute(
        self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        match self {
            Command::PasteOcrImage => {
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "请先完成或取消当前任务再识别图片"
                );
                const MAX_BYTES: u64 = 30 * 1024 * 1024;
                const MAX_PIXELS: u64 = 40_000_000;
                let item = cx.read_from_clipboard();
                let native_paths = native_clipboard_paths();
                let mut source = None;
                if let Some(item) = item.as_ref() {
                    if let Some(image) = item.entries().iter().find_map(|entry| match entry {
                        gpui::ClipboardEntry::Image(image) => Some(image.bytes.clone()),
                        _ => None,
                    }) {
                        ensure!(image.len() as u64 <= MAX_BYTES, "剪贴板图片超过 30 MB");
                        source = Some(ClipboardSource::Bytes(image));
                    } else {
                        let text_paths = item
                            .text()
                            .map(|text| clipboard_image_paths(&text))
                            .unwrap_or_default();
                        if let Some(path) = text_paths
                            .into_iter()
                            .chain(native_paths.iter().cloned())
                            .find(|path| supported_image_path(path) && path.is_file())
                        {
                            source = Some(ClipboardSource::Path(path));
                        }
                    }
                }
                if source.is_none() {
                    source = native_paths
                        .into_iter()
                        .find(|path| supported_image_path(path) && path.is_file())
                        .map(ClipboardSource::Path)
                        .or_else(|| native_clipboard_image().map(ClipboardSource::Bytes));
                }
                let source = source.context("剪贴板中没有图片。请复制截图或图片文件后再试")?;
                // Reading a file, checking dimensions before full decode, and
                // PNG encoding all happen inside the cancellable background
                // task; the UI thread only inspects the clipboard entry.
                app.begin(
                    "正在转换并识别剪贴板图片…",
                    move |lib, cancel, _| {
                        ensure!(!cancel.load(std::sync::atomic::Ordering::SeqCst), "已取消");
                        let bytes = match source {
                            ClipboardSource::Bytes(bytes) => bytes,
                            ClipboardSource::Path(path) => {
                                let size = std::fs::metadata(&path)
                                    .with_context(|| {
                                        format!("无法读取剪贴板图片：{}", path.display())
                                    })?
                                    .len();
                                ensure!(size <= MAX_BYTES, "剪贴板图片超过 30 MB");
                                std::fs::read(&path).context("无法读取剪贴板中的图片文件")?
                            }
                        };
                        ensure!(!bytes.is_empty(), "剪贴板图片为空");
                        ensure!(bytes.len() as u64 <= MAX_BYTES, "剪贴板图片超过 30 MB");
                        let reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
                            .with_guessed_format()
                            .context("无法判断剪贴板图片格式")?;
                        let (width, height) =
                            reader.into_dimensions().context("无法读取剪贴板图片尺寸")?;
                        ensure!(
                            u64::from(width) * u64::from(height) <= MAX_PIXELS,
                            "剪贴板图片尺寸过大"
                        );
                        let decoded = image::load_from_memory(&bytes).context(
                            "无法读取剪贴板图片；支持 PNG、JPEG、WebP、TIFF、BMP 和 GIF",
                        )?;
                        let mut png = Vec::new();
                        decoded
                            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                            .context("无法转换剪贴板图片")?;
                        ensure!(
                            png.len() as u64 <= MAX_BYTES,
                            "转换后的图片超过 30 MB，请先缩小截图后重试"
                        );
                        let dir = lib.root.join("ocr-clipboard");
                        std::fs::create_dir_all(&dir)?;
                        let path = dir.join(format!("{}.png", id()));
                        let _guard = ClipboardImageGuard(path.clone());
                        std::fs::write(&path, &png)
                            .with_context(|| format!("无法写入临时图片：{}", path.display()))?;
                        ai::ocr_pasted(&lib, &path, &cancel).map(Outcome::Ocr)
                    },
                );
            }
            Command::OcrDelete(page_id) => {
                ensure!(!page_id.is_empty(), "识别记录无效");
                let view = cx.entity().downgrade();
                window.open_dialog(cx, move |dialog, window, _| {
                    let view = view.clone();
                    dialog
                        .title("删除识别记录？")
                        .confirm()
                        .w((window.viewport_size().width - px(32.)).min(px(440.)))
                        .button_props(
                            DialogButtonProps::default()
                                .cancel_text("取消")
                                .ok_text("删除")
                                .ok_variant(ButtonVariant::Danger),
                        )
                        .child(
                            div()
                                .text_sm()
                                .child("只删除本机识别文本；原始图片不纳入备份，删除后无法恢复。"),
                        )
                        .on_ok({
                            let page_id = page_id.clone();
                            move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    match ai::delete_record(&this.lib, "ocr", &page_id) {
                                        Ok(()) => {
                                            this.refresh();
                                            this.report_status(
                                                FeedbackKind::Info,
                                                "已删除识别记录".into(),
                                            );
                                        }
                                        Err(error) => this.report_status(
                                            FeedbackKind::Error,
                                            format!("删除失败：{error:#}"),
                                        ),
                                    }
                                    cx.notify();
                                });
                                true
                            }
                        })
                });
            }

            Command::Delete => app.open_speaking_delete_dialog(window, cx)?,
            Command::Score => {
                let path = app.recorded.clone().context("请先录音或选择录音文件")?;
                let reference = app.value(crate::InputKey::Reference, cx);
                ensure!(!reference.trim().is_empty(), "请先转写题目音频");
                app.begin("正在转写并对齐录音…", move |lib, cancel, _| {
                    let cues = ai::transcribe(&lib, &path, &cancel)?;
                    let actual = cues
                        .iter()
                        .map(|c| c.text.clone())
                        .collect::<Vec<_>>()
                        .join(" ");
                    let mut score = ai::score(&reference, &actual)?;
                    let duration = cues.last().map(|c| c.end).unwrap_or(0.);
                    let wpm = if duration > 0. { (score["words"].as_f64().unwrap_or(0.) * 60. / duration).round() } else { 0. };
                    let feedback = ai::chat(&lib, clarora_gpui::language::TargetLang::from_library(&lib).shadowing_feedback(), &score.to_string(), &[], &cancel, |_| {}).unwrap_or_else(|_| "已完成识别文本对齐；未取得 AI 点评。".into());
                    ensure!(!cancel.load(Ordering::SeqCst), "已取消");
                    score["attemptId"] = json!(id());
                    score["kind"] = json!("shadow");
                    score["createdAt"] = json!(now());
                    score["status"] = json!("completed");
                    score["feedback"] = json!(feedback);
                    score["score"] = json!({"accuracy":(score["accuracy"].as_f64().unwrap_or(0.)*100.).round(),"completeness":(score["completeness"].as_f64().unwrap_or(0.)*100.).round(),"wpm":wpm,"missed":score["missed"],"wrong":score["wrong"],"extra":score["extra"]});
                    ai::save_record(&lib, "speaking", score.clone())?;
                    Ok(Outcome::Output(format!(
                        "文本对齐准确度：{:.0}% · 完整度：{:.0}% · 语速：{wpm:.0} WPM\n\n识别：{actual}\n\n漏读：{}\n\n读错：{}\n\n多读：{}\n\n{feedback}",
                        score["accuracy"].as_f64().unwrap_or(0.) * 100.,
                        score["completeness"].as_f64().unwrap_or(0.) * 100.,
                        score["missed"], score["wrong"], score["extra"]
                    )))
                });
            }

            Command::Record => {
                ensure!(app.recording.is_none(), "正在录音");
                app.media.player.set("pause", "yes");
                let path = app
                    .lib
                    .root
                    .join("recordings")
                    .join(format!("{}.wav", id()));
                app.recording = Some(Recorder::start(path));
                app.report_status(FeedbackKind::Info, "正在录音，完成后点击停止".into());
            }

            Command::StopRecord => {
                let recorder = app.recording.take().context("没有正在进行的录音")?;
                app.begin("正在保存录音…", move |_, _, _| {
                    Ok(Outcome::Recording(recorder.finish()?))
                });
            }

            Command::TtsVoice(voice) => {
                ensure!((0..54).contains(&voice), "音色编号无效");
                app.tts.voice = voice;
                app.lib.set_setting("tts_voice", &voice.to_string())?;
            }

            Command::TtsSpeed(speed) => {
                ensure!(speed.is_finite() && (0.5..=2.).contains(&speed), "语速无效");
                app.tts.speed = speed;
                app.lib.set_setting("tts_speed", &speed.to_string())?;
            }

            Command::TtsDownload => {
                app.begin_model_download(model_controller::Request::Kokoro)?;
            }

            Command::TtsGenerate => {
                let body = app.value(crate::InputKey::TtsText, cx);
                app.audio.library.filter = 0;
                app.audio.library.sort = 0;
                app.set(crate::InputKey::LibrarySearch, "", window, cx);
                ensure!(!body.trim().is_empty(), "请先输入要合成的文字");
                ensure!(!app.audio.practice_id.is_empty(), "请先新建或选择练习组");
                let mut name = app.value(crate::InputKey::TtsName, cx);
                if name.trim().is_empty() {
                    name = format!("Kokoro · {}", chrono::Local::now().format("%m-%d %H:%M:%S"));
                }
                let group = app.audio.practice_id.clone();
                let voice = app.tts.voice;
                let speed = app.tts.speed;
                app.begin_scoped(
                    TaskScope::Application,
                    "正在本机生成语音（首次加载模型需稍候）…",
                    move |lib, cancel, _| {
                        let row = tts::generate(
                            &lib,
                            &tts::model_dir(&lib),
                            &group,
                            &name,
                            &body,
                            voice,
                            speed,
                            &cancel,
                        )?;
                        Ok(Outcome::TtsReady(row))
                    },
                );
            }

            Command::TtsPlay => {
                let row = app.tts.last.clone().context("请先生成音频")?;
                ensure!(
                    PathBuf::from(text(&row, "audio_uri")).is_file(),
                    "生成的音频已被移除"
                );
                app.audio.blind.enabled = false;
                app.page_scroll.set_offset(point(px(0.), px(0.)));
                app.handle(Action::Audio(text(&row, "id")), window, cx);
            }

            Command::GroupCheck => app.prepare_speaking_group_check(window, cx)?,
        }
        Ok(())
    }
}

// Completion policy belongs to this domain: cancellation may race a durable commit.
pub(super) enum Completed {
    Ocr(String),
    Recording(PathBuf),
}
impl Completed {
    pub(super) fn apply(
        self,
        app: &mut AppView,
        context: &mut Completion,
        _window: &mut Window,
        _cx: &mut Context<AppView>,
    ) {
        match self {
            Completed::Ocr(text) if !context.cancelled => {
                app.ocr.text = text.clone();
                app.output = text;
                app.report_status(FeedbackKind::Info, "图片文字已识别".into());
            }

            Completed::Recording(path) => {
                app.recorded = Some(path);
                app.report_status(FeedbackKind::Info, "录音已保存，可转写评分".into());
            }

            _ => app.report_status(FeedbackKind::Info, "已取消".into()),
        }
    }
}
