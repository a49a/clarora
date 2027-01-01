use crate::object_storage::check_cancel;
use anyhow::{Context, Result, bail, ensure};
mod douyin;
mod social;
pub(crate) use social::{instagram_post_url, valid_instagram_shortcode};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
pub type Cancel = Arc<AtomicBool>;
pub fn cancel_token() -> Cancel {
    Arc::new(AtomicBool::new(false))
}
pub fn tool(name: &str) -> Result<PathBuf> {
    let binary = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.into()
    };
    if crate::runtime::packaged() {
        let parent = crate::runtime::executable_dir().context("无法读取安装目录")?;
        return [parent.join("tools").join(&binary), parent.join(&binary)]
            .into_iter()
            .find(|path| path.is_file())
            .with_context(|| format!("安装包缺少 {binary}，请重新安装完整版本"));
    }
    let mut dirs =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect::<Vec<_>>();
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
    ]);
    if let Some(home) = dirs::home_dir() {
        dirs.push(home.join(".local/bin"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join("Microsoft/WinGet/Links"));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        dirs.insert(0, parent.join("tools"));
        dirs.insert(0, parent.into());
    }
    dirs.into_iter()
        .filter(|d| d.is_absolute())
        .map(|d| d.join(&binary))
        .find(|p| p.is_file())
        .with_context(|| format!("未找到 {binary}，请安装并加入 PATH"))
}
pub(crate) fn check_deno(executable: &Path, cancel: &Cancel) -> Result<String> {
    let output = run(
        executable,
        &["--version".into()],
        cancel,
        Duration::from_secs(15),
    )?;
    let line = output.lines().next().unwrap_or_default();
    let mut version = line.split_whitespace();
    let name = version.next();
    let numbers = version
        .next()
        .and_then(|release| release.split(['-', '+']).next())
        .and_then(|release| {
            let mut parts = release.split('.');
            Some((
                parts.next()?.parse::<u32>().ok()?,
                parts.next()?.parse::<u32>().ok()?,
                parts.next()?.parse::<u32>().ok()?,
            ))
        });
    ensure!(
        name == Some("deno") && numbers.is_some_and(|numbers| numbers >= (2, 3, 0)),
        "yt-dlp 需要 Deno 2.3.0 或更新版本，检测结果：{line}"
    );
    Ok(line.to_owned())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoDownloadProgress {
    Downloading {
        audio: bool,
        downloaded: u64,
        total: Option<u64>,
    },
    Finalizing,
}

type DownloadReporter = Arc<dyn Fn(VideoDownloadProgress) + Send + Sync>;

fn download_progress(line: &[u8]) -> Option<VideoDownloadProgress> {
    let line = std::str::from_utf8(line).ok()?.trim();
    let mut fields = line.split('|');
    match fields.next()? {
        "clarora-progress" => {
            let extension = fields.next()?;
            let video_codec = fields.next()?;
            let audio_codec = fields.next()?;
            let has_codec = |codec| !matches!(codec, "" | "none" | "NA");
            let audio = match extension {
                "vtt" | "srt" | "ass" | "ssa" | "ttml" | "dfxp" | "json3" | "srv1" | "srv2"
                | "srv3" => return None,
                _ if has_codec(video_codec) => false,
                _ if has_codec(audio_codec) => true,
                "m4a" => true,
                "mp4" | "webm" | "mkv" => false,
                _ => return None,
            };
            let downloaded = fields.next()?.parse().ok()?;
            let total = fields.next()?.parse().ok();
            let estimate = fields
                .next()?
                .parse::<f64>()
                .ok()
                .filter(|size| size.is_finite() && *size >= 1.)
                .map(|size| size.ceil() as u64);
            let total = total.filter(|&size| size > 0).or(estimate);
            Some(VideoDownloadProgress::Downloading {
                audio,
                downloaded,
                total,
            })
        }
        "clarora-finalizing" => {
            let processor = fields.next()?;
            (matches!(
                processor,
                "Merger" | "VideoRemuxer" | "EmbedSubtitle" | "MoveFiles"
            ) && fields.next()? == "started")
                .then_some(VideoDownloadProgress::Finalizing)
        }
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum Capture {
    Tail(usize),
    Head(usize),
}

fn drain(mut stream: impl Read, report: Option<DownloadReporter>, capture: Capture) -> Vec<u8> {
    let mut tail = vec![];
    let mut line = Vec::new();
    let mut last_transfer = None;
    let mut chunk = [0u8; 8192];
    while let Ok(n) = stream.read(&mut chunk) {
        if n == 0 {
            break;
        }
        if let Some(report) = &report {
            for part in chunk[..n].split_inclusive(|&byte| byte == b'\n') {
                if line.len() <= 512 {
                    line.extend_from_slice(part);
                }
                if part.ends_with(b"\n") {
                    if line.len() <= 512
                        && let Some(progress) = download_progress(&line)
                    {
                        let send = match progress {
                            VideoDownloadProgress::Downloading {
                                audio,
                                downloaded,
                                total,
                            } => {
                                let now = Instant::now();
                                let due = last_transfer.is_none_or(|(last_audio, last_update)| {
                                    last_audio != audio
                                        || now.duration_since(last_update)
                                            >= Duration::from_millis(250)
                                }) || total.is_some_and(|total| downloaded >= total);
                                if due {
                                    last_transfer = Some((audio, now));
                                }
                                due
                            }
                            VideoDownloadProgress::Finalizing => true,
                        };
                        if send {
                            report(progress);
                        }
                    }
                    line.clear();
                }
            }
        }
        match capture {
            Capture::Tail(limit) => {
                tail.extend_from_slice(&chunk[..n]);
                if tail.len() > limit {
                    tail.drain(..tail.len() - limit);
                }
            }
            Capture::Head(limit) => {
                if tail.len() < limit {
                    let take = n.min(limit - tail.len());
                    tail.extend_from_slice(&chunk[..take]);
                }
            }
        }
    }
    tail
}
#[cfg(windows)]
struct Job(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}
/// Waits run on worker threads; both streams are drained and every nonzero exit fails.
pub fn run(
    executable: &Path,
    args: &[String],
    cancel: &Cancel,
    timeout: Duration,
) -> Result<String> {
    let output = run_output(
        executable,
        args,
        cancel,
        timeout,
        None,
        false,
        Capture::Tail(1024 * 1024),
    )?;
    if !output.status.success() {
        return Err(command_failure(executable, &output.stderr));
    }
    String::from_utf8(output.stdout).context("命令输出不是 UTF-8")
}

/// Run a command and return bounded stdout bytes (for media transcoding pipes).
pub fn run_bytes(
    executable: &Path,
    args: &[String],
    cancel: &Cancel,
    timeout: Duration,
) -> Result<Vec<u8>> {
    let output = run_output(
        executable,
        args,
        cancel,
        timeout,
        None,
        true,
        Capture::Head(4 * 1024 * 1024),
    )?;
    if !output.status.success() {
        return Err(command_failure(executable, &output.stderr));
    }
    Ok(output.stdout)
}

/// Like [`run`], but lowers child scheduling priority so heavy background work
/// (ASR transcription, FFmpeg extraction) does not starve GUI typing or playback.
pub fn run_background(
    executable: &Path,
    args: &[String],
    cancel: &Cancel,
    timeout: Duration,
) -> Result<String> {
    let output = run_output(
        executable,
        args,
        cancel,
        timeout,
        None,
        true,
        Capture::Tail(1024 * 1024),
    )?;
    if !output.status.success() {
        return Err(command_failure(executable, &output.stderr));
    }
    String::from_utf8(output.stdout).context("命令输出不是 UTF-8")
}

fn run_output(
    executable: &Path,
    args: &[String],
    cancel: &Cancel,
    timeout: Duration,
    report: Option<DownloadReporter>,
    low_priority: bool,
    stdout_capture: Capture,
) -> Result<Output> {
    ensure!(!cancel.load(Ordering::SeqCst), "已取消");
    let mut cmd = Command::new(executable);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
        if low_priority {
            unsafe {
                cmd.pre_exec(|| {
                    libc::setpriority(libc::PRIO_PROCESS, 0, 10);
                    Ok(())
                });
            }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        let flags = if low_priority {
            CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS
        } else {
            CREATE_NO_WINDOW
        };
        cmd.creation_flags(flags);
    }
    let mut child = cmd
        .spawn()
        .with_context(|| format!("无法启动 {}", executable.display()))?;
    #[cfg(windows)]
    let _job = unsafe {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::*;
        let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if handle.is_null()
            || SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as _,
                std::mem::size_of_val(&limits) as u32,
            ) == 0
            || AssignProcessToJobObject(handle, child.as_raw_handle() as _) == 0
        {
            let _ = child.kill();
            let _ = child.wait();
            if !handle.is_null() {
                windows_sys::Win32::Foundation::CloseHandle(handle);
            }
            bail!("无法创建下载进程组");
        }
        Job(handle)
    };
    let stdout = child.stdout.take().context("stdout")?;
    let stderr = child.stderr.take().context("stderr")?;
    let stderr_report = report.clone();
    let out = thread::spawn(move || drain(stdout, report, stdout_capture));
    let err = thread::spawn(move || drain(stderr, stderr_report, Capture::Tail(1024 * 1024)));
    let start = Instant::now();
    let mut aborted = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {}
            Err(error) => break Err(error),
        }
        if cancel.load(Ordering::SeqCst) || start.elapsed() > timeout {
            aborted = true;
            #[cfg(unix)]
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
            let _ = child.kill();
            break child.wait();
        }
        thread::sleep(Duration::from_millis(40));
    };
    #[cfg(unix)]
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    #[cfg(windows)]
    drop(_job);
    // Keep the invocation's reports scoped even if polling or waiting failed.
    if status.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let out = out.join().unwrap_or_default();
    let err = err.join().unwrap_or_default();
    if aborted {
        bail!(if cancel.load(Ordering::SeqCst) {
            "已取消"
        } else {
            "任务超时，已停止"
        })
    }
    Ok(Output {
        status: status?,
        stdout: out,
        stderr: err,
    })
}

fn command_failure(executable: &Path, stderr: &[u8]) -> anyhow::Error {
    anyhow::anyhow!(
        "{} 执行失败：{}",
        executable.file_name().unwrap_or_default().to_string_lossy(),
        String::from_utf8_lossy(&stderr[stderr.len().saturating_sub(4000)..])
    )
}
pub fn normalize_bilibili(input: &str) -> Result<String> {
    let text = input.trim();
    let id = regex::Regex::new(r"^(BV[0-9A-Za-z]{10}|av[1-9][0-9]*)$")?;
    if id.is_match(text) {
        return Ok(format!("https://www.bilibili.com/video/{text}"));
    }
    let link = share_link(text).context("请输入完整 bilibili 视频链接或 BV 号")?;
    let url = url::Url::parse(link)?;
    ensure!(
        url.scheme() == "https"
            && [
                Some("www.bilibili.com"),
                Some("m.bilibili.com"),
                Some("bilibili.com")
            ]
            .contains(&url.host_str())
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none(),
        "仅支持 bilibili 完整视频链接，短链接请先在浏览器展开"
    );
    let video = url
        .path()
        .trim_end_matches('/')
        .strip_prefix("/video/")
        .context("请输入普通视频链接")?;
    ensure!(id.is_match(video), "BV/av 编号无效");
    let pages = url
        .query_pairs()
        .filter(|(k, _)| k == "p")
        .map(|(_, v)| v.into_owned())
        .collect::<Vec<_>>();
    ensure!(pages.len() <= 1, "重复的分 P 参数");
    let suffix = if let Some(p) = pages.first() {
        ensure!(
            regex::Regex::new(r"^[1-9][0-9]{0,4}$")?.is_match(p),
            "分 P 参数无效"
        );
        format!("?p={p}")
    } else {
        String::new()
    };
    Ok(format!("https://www.bilibili.com/video/{video}{suffix}"))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoSource {
    Douyin,
    Facebook,
    Instagram,
    TikTok,
    Weibo,
    X,
    YouTube,
}

pub enum VideoLink {
    Bilibili(String),
    External(VideoSource, String),
}

pub fn resolve_video_link(input: &str, cancel: &Cancel) -> Result<VideoLink> {
    match normalize_video_link(input)? {
        VideoLink::Bilibili(url) => Ok(VideoLink::Bilibili(url)),
        VideoLink::External(source, url) => {
            let resolved = match source {
                VideoSource::YouTube => url,
                VideoSource::Douyin => douyin::resolve(&url, cancel)?,
                VideoSource::TikTok => resolve_tiktok(&url, cancel)?,
                VideoSource::Facebook
                | VideoSource::Instagram
                | VideoSource::Weibo
                | VideoSource::X => social::resolve(source, url::Url::parse(&url)?, cancel)?,
            };
            Ok(VideoLink::External(source, resolved))
        }
    }
}

pub fn normalize_video_link(input: &str) -> Result<VideoLink> {
    let text = input.trim();
    let url = share_link(text).map(url::Url::parse).transpose()?;
    if let Some(url) = &url
        && let Some(source) = url.host_str().and_then(social::source_for_host)
    {
        return social::normalize(source, url).map(|url| VideoLink::External(source, url));
    }
    match url.as_ref().and_then(url::Url::host_str) {
        Some(host) if youtube_host(host) => {
            normalize_youtube(text).map(|url| VideoLink::External(VideoSource::YouTube, url))
        }
        Some(host) if douyin_host(host) => {
            normalize_douyin(text).map(|url| VideoLink::External(VideoSource::Douyin, url))
        }
        Some(host) if tiktok_host(host) => {
            normalize_tiktok(text).map(|url| VideoLink::External(VideoSource::TikTok, url))
        }
        Some("www.bilibili.com" | "m.bilibili.com" | "bilibili.com") => {
            normalize_bilibili(text).map(VideoLink::Bilibili)
        }
        None if douyin_id(text) => {
            // Bare numeric IDs stay Douyin for compatibility; a TikTok bare ID
            // is indistinguishable, so generic import must not guess between
            // the two platforms. TikTok needs a full/short link.
            normalize_douyin(text).map(|url| VideoLink::External(VideoSource::Douyin, url))
        }
        None if text.starts_with("BV") || text.starts_with("av") => {
            normalize_bilibili(text).map(VideoLink::Bilibili)
        }
        _ => bail!(
            "请粘贴 B 站、YouTube、抖音、TikTok、微博、X、Facebook 或 Instagram 的视频链接，或输入有效的 BV / av 编号"
        ),
    }
}

fn share_link(text: &str) -> Option<&str> {
    static LINKS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"https?://[^\s<>"「」『』【】，。；！？、）]+"#)
            .expect("valid video link pattern")
    });
    LINKS
        .find(text)
        .map(|link| link.as_str().trim_end_matches([')', ',', '.']))
}

fn youtube_host(host: &str) -> bool {
    matches!(
        host,
        "www.youtube.com"
            | "youtube.com"
            | "m.youtube.com"
            | "music.youtube.com"
            | "youtu.be"
            | "www.youtube-nocookie.com"
    )
}

fn douyin_host(host: &str) -> bool {
    matches!(
        host,
        "www.douyin.com"
            | "douyin.com"
            | "m.douyin.com"
            | "v.douyin.com"
            | "www.iesdouyin.com"
            | "iesdouyin.com"
    )
}

fn douyin_id(value: &str) -> bool {
    (15..=25).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn tiktok_host(host: &str) -> bool {
    matches!(
        host,
        "www.tiktok.com" | "tiktok.com" | "m.tiktok.com" | "vm.tiktok.com" | "vt.tiktok.com"
    )
}

fn tiktok_id(value: &str) -> bool {
    (15..=25).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn tiktok_short_host(host: &str) -> bool {
    matches!(host, "vm.tiktok.com" | "vt.tiktok.com")
}

impl VideoSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Douyin => "抖音",
            Self::Facebook => "Facebook",
            Self::Instagram => "Instagram",
            Self::TikTok => "TikTok",
            Self::Weibo => "微博",
            Self::X => "X",
            Self::YouTube => "YouTube",
        }
    }

    pub(crate) fn cache_folder(self) -> &'static str {
        match self {
            Self::Douyin => "remote-douyin",
            Self::Facebook => "remote-facebook",
            Self::Instagram => "remote-instagram",
            Self::TikTok => "remote-tiktok",
            Self::Weibo => "remote-weibo",
            Self::X => "remote-x",
            Self::YouTube => "remote-youtube",
        }
    }

    pub fn from_cache_folder(folder: &str) -> Option<Self> {
        [
            Self::Douyin,
            Self::Facebook,
            Self::Instagram,
            Self::TikTok,
            Self::Weibo,
            Self::X,
            Self::YouTube,
        ]
        .into_iter()
        .find(|source| source.cache_folder() == folder)
    }
}
/// Browser cookie source for YouTube imports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YoutubeBrowser {
    Brave,
    Chrome,
    Edge,
    Firefox,
    Safari,
    Vivaldi,
}
impl YoutubeBrowser {
    pub fn id(self) -> &'static str {
        match self {
            Self::Brave => "brave",
            Self::Chrome => "chrome",
            Self::Edge => "edge",
            Self::Firefox => "firefox",
            Self::Safari => "safari",
            Self::Vivaldi => "vivaldi",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Brave => "Brave",
            Self::Chrome => "Chrome",
            Self::Edge => "Edge",
            Self::Firefox => "Firefox",
            Self::Safari => "Safari",
            Self::Vivaldi => "Vivaldi",
        }
    }
    pub fn from_id(id: &str) -> Option<Self> {
        YOUTUBE_BROWSERS
            .iter()
            .copied()
            .find(|browser| browser.id() == id)
    }
}
#[cfg(target_os = "macos")]
pub const YOUTUBE_BROWSERS: &[YoutubeBrowser] = &[
    YoutubeBrowser::Chrome,
    YoutubeBrowser::Edge,
    YoutubeBrowser::Firefox,
    YoutubeBrowser::Safari,
    YoutubeBrowser::Brave,
    YoutubeBrowser::Vivaldi,
];
#[cfg(target_os = "windows")]
pub const YOUTUBE_BROWSERS: &[YoutubeBrowser] = &[
    YoutubeBrowser::Firefox,
    YoutubeBrowser::Chrome,
    YoutubeBrowser::Edge,
    YoutubeBrowser::Brave,
    YoutubeBrowser::Vivaldi,
];
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const YOUTUBE_BROWSERS: &[YoutubeBrowser] = &[YoutubeBrowser::Chrome, YoutubeBrowser::Firefox];
pub fn should_prompt_video_auth(browser: Option<YoutubeBrowser>, error: &anyhow::Error) -> bool {
    browser.is_none() && is_video_auth_error(error)
}

fn is_video_auth_error(error: &anyhow::Error) -> bool {
    let text = format!("{error:#}").to_ascii_lowercase();
    text.contains("sign in to confirm") || text.contains("use --cookies-from-browser")
}
pub fn normalize_youtube(input: &str) -> Result<String> {
    let link = share_link(input.trim()).context("请输入完整 YouTube 视频链接")?;
    let url = url::Url::parse(link)?;
    ensure!(
        url.scheme() == "https"
            && url.host_str().is_some_and(youtube_host)
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none(),
        "仅支持 YouTube 单视频链接"
    );
    let path = url.path().trim_end_matches('/');
    let id = if url.host_str() == Some("youtu.be") {
        path.trim_start_matches('/')
            .split('/')
            .next()
            .map(str::to_owned)
    } else if path == "/watch" {
        url.query_pairs()
            .find(|(key, _)| key == "v")
            .map(|(_, value)| value.into_owned())
    } else {
        path.strip_prefix("/shorts/")
            .or_else(|| path.strip_prefix("/live/"))
            .or_else(|| path.strip_prefix("/embed/"))
            .and_then(|value| value.split('/').next())
            .map(str::to_owned)
    }
    .context("YouTube 链接缺少视频 ID")?;
    ensure!(
        regex::Regex::new(r"^[A-Za-z0-9_-]{11}$")?.is_match(&id),
        "YouTube 视频 ID 无效"
    );
    Ok(format!("https://www.youtube.com/watch?v={id}"))
}
pub fn normalize_douyin(input: &str) -> Result<String> {
    let text = input.trim();
    if douyin_id(text) {
        return Ok(format!("https://www.douyin.com/video/{text}"));
    }
    let link = share_link(text).context("请输入完整抖音视频链接")?;
    let url = url::Url::parse(link)?;
    ensure!(
        url.scheme() == "https"
            && url.host_str().is_some_and(douyin_host)
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none(),
        "仅支持抖音视频链接"
    );
    let host = url.host_str().unwrap_or_default();
    let path = url.path().trim_end_matches('/');
    if host == "v.douyin.com" {
        let code = path.trim_start_matches('/');
        ensure!(
            !code.is_empty()
                && code.len() <= 64
                && code
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'),
            "抖音短链接无效"
        );
        return Ok(format!("https://v.douyin.com/{code}/"));
    }
    ensure!(
        !path.starts_with("/note/") && !path.starts_with("/share/note/"),
        "暂不支持抖音图文作品，请分享视频链接"
    );
    let id = if let Some(value) = path
        .strip_prefix("/video/")
        .or_else(|| path.strip_prefix("/share/video/"))
    {
        value.split('/').next().map(str::to_owned)
    } else {
        url.query_pairs()
            .find(|(key, _)| key == "modal_id")
            .map(|(_, value)| value.into_owned())
    }
    .context("抖音链接缺少视频 ID")?;
    ensure!(douyin_id(&id), "抖音视频 ID 无效");
    Ok(format!("https://www.douyin.com/video/{id}"))
}

pub fn normalize_tiktok(input: &str) -> Result<String> {
    let text = input.trim();
    if tiktok_id(text) {
        return Ok(format!("https://www.tiktok.com/@_/video/{text}"));
    }
    let link = share_link(text).context("请输入完整 TikTok 视频链接")?;
    let url = url::Url::parse(link)?;
    ensure!(
        url.scheme() == "https"
            && url.host_str().is_some_and(tiktok_host)
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none(),
        "仅支持 TikTok 视频链接"
    );
    let host = url.host_str().unwrap_or_default();
    let path = url.path().trim_end_matches('/');
    if tiktok_short_host(host) {
        let code = path.trim_start_matches('/');
        ensure!(
            !code.is_empty()
                && code.len() <= 64
                && code
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'),
            "TikTok 短链接无效"
        );
        return Ok(format!("https://{host}/{code}/"));
    }
    let path = path.trim_start_matches('/');
    let segments = path.split('/').collect::<Vec<_>>();
    let (user, id) = match segments.as_slice() {
        [user, "video", id] if user.starts_with('@') && tiktok_id(id) => {
            ((*user).to_owned(), (*id).to_owned())
        }
        ["video", id] if tiktok_id(id) => ("@_".into(), (*id).to_owned()),
        ["t", id] if tiktok_id(id) => ("@_".into(), (*id).to_owned()),
        _ => bail!("请复制包含视频的 TikTok 作品链接"),
    };
    Ok(format!("https://www.tiktok.com/{user}/video/{id}"))
}

fn resolve_tiktok(link: &str, cancel: &Cancel) -> Result<String> {
    let normalized = normalize_tiktok(link)?;
    let url = url::Url::parse(&normalized)?;
    if !url.host_str().is_some_and(tiktok_short_host) {
        return Ok(normalized);
    }
    check_cancel(cancel)?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .redirect(reqwest::redirect::Policy::none())
                .user_agent("Mozilla/5.0")
                .build()?;
            let mut url = url;
            for _ in 0..5 {
                let reply = crate::ai_chat::request(cancel, client.get(url.clone()).send())
                    .await
                    .context("无法打开 TikTok 短链接，请尝试复制作品的完整链接")?;
                let location = reply
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .filter(|_| reply.status().is_redirection())
                    .context("TikTok 短链接未跳转到作品，请复制完整链接")?;
                let redirect = url.join(location.to_str()?)?;
                let canonical = normalize_tiktok(redirect.as_str())
                    .context("TikTok 短链接未指向本站的视频作品")?;
                url = url::Url::parse(&canonical)?;
                if !url.host_str().is_some_and(tiktok_short_host) {
                    return Ok(canonical);
                }
            }
            bail!("TikTok 短链接跳转次数过多，请复制完整链接")
        })
}

fn download_tiktok(root: &Path, input: &str, cancel: &Cancel) -> Result<PathBuf> {
    let url = resolve_tiktok(input, cancel)?;
    download_cached(
        root,
        DownloadCache {
            folder: VideoSource::TikTok.cache_folder(),
            stage_prefix: ".tiktok-",
            noun: "TikTok",
        },
        &url,
        cancel,
        |directory| {
            download_into(
                directory,
                &url,
                None,
                &["--socket-timeout", "30", "--use-extractors", "tiktok"],
                cancel,
                None,
            )
        },
    )
    .map(|(path, _)| path)
}
fn download_into(
    directory: &Path,
    url: &str,
    browser: Option<YoutubeBrowser>,
    options: &[&str],
    cancel: &Cancel,
    report: Option<DownloadReporter>,
) -> Result<PathBuf> {
    let yt = tool("yt-dlp")?;
    let ffmpeg = tool("ffmpeg")?;
    fs::create_dir_all(directory)?;
    let result = (|| {
        let mut args = [
            "--ignore-config",
            "--no-playlist",
            "--no-simulate",
            "--no-color",
            "--encoding",
            "utf-8",
            "--retries",
            "2",
            "--fragment-retries",
            "2",
            // Prefer hardware-friendly H.264 when available at >=1080p; otherwise
            // allow VP9/HEVC/AV1 bestvideo so YouTube/Bilibili never downgrade to 720p/360p.
            "--format",
            "bv*[height>=1080][vcodec^=avc1]+ba[acodec^=mp4a]/bv*+ba/b[ext=mp4]/b",
            "--merge-output-format",
            "mp4",
            "--remux-video",
            "mp4",
            "--write-subs",
            "--sub-langs",
            "en.*,zh.*,ai-en.*,ai-zh.*",
            "--embed-subs",
            "--windows-filenames",
            "--print",
            "after_move:%(filepath)j",
            "--output",
            "%(title).100B [%(id)s].%(ext)s",
        ]
        .map(String::from)
        .to_vec();
        if report.is_some() {
            args.extend([
                "--progress",
                "--newline",
                "--progress-template",
                "download:clarora-progress|%(info.ext)s|%(info.vcodec)s|%(info.acodec)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s",
                "--progress-template",
                "postprocess:clarora-finalizing|%(progress.postprocessor)s|%(progress.status)s",
            ].map(str::to_owned));
        } else {
            args.push("--no-progress".into());
        }
        if let Some(browser) = browser {
            args.extend(["--cookies-from-browser".into(), browser.id().into()]);
        }
        if let Ok(deno) = tool("deno") {
            args.extend([
                "--js-runtimes".into(),
                format!("deno:{}", deno.to_string_lossy()),
            ]);
        }
        args.extend(options.iter().map(|arg| (*arg).to_owned()));
        args.extend([
            "--ffmpeg-location".into(),
            ffmpeg
                .parent()
                .context("ffmpeg路径")?
                .to_string_lossy()
                .into_owned(),
            "--paths".into(),
            directory.to_string_lossy().into_owned(),
            "--".into(),
            url.to_owned(),
        ]);
        let output = run_output(
            &yt,
            &args,
            cancel,
            Duration::from_secs(1800),
            report,
            true,
            Capture::Tail(1024 * 1024),
        )
        .map_err(|error| describe_browser_download_error(browser, error))?;
        check_cancel(cancel)?;
        if output.status.success() {
            return finished_download_path(directory, output.stdout);
        }

        let failure =
            describe_browser_download_error(browser, command_failure(&yt, &output.stderr));
        // yt-dlp can return 1 for a missing subtitle even after moving the merged media.
        if output.status.code() != Some(1)
            || !String::from_utf8_lossy(&output.stderr).lines().any(|line| {
                line.trim_start()
                    .starts_with("WARNING: Skipping embedding ")
                    && line
                        .trim_end()
                        .ends_with(" subtitle because the file is missing")
            })
        {
            return Err(failure);
        }

        let recovered = (|| {
            let path = finished_download_path(directory, output.stdout)?;
            let probe = tool("ffprobe")?;
            require_video_picture(&probe, &path, cancel)?;
            ensure!(
                has_media_stream(&probe, &path, "a:0", cancel)?,
                "成品缺少音轨"
            );
            Ok::<_, anyhow::Error>(path)
        })();
        check_cancel(cancel)?;
        recovered.map_err(|error| {
            failure.context(format!("字幕下载失败且无法验证音视频成品：{error:#}"))
        })
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(directory);
    }
    result
}

fn finished_download_path(directory: &Path, stdout: Vec<u8>) -> Result<PathBuf> {
    let text = String::from_utf8(stdout).context("命令输出不是 UTF-8")?;
    let file = text
        .lines()
        .filter_map(|line| serde_json::from_str::<String>(line).ok())
        .next_back()
        .context("下载器未返回完整视频")?;
    let path = PathBuf::from(file).canonicalize()?;
    ensure!(
        path.is_file()
            && path.starts_with(directory.canonicalize()?)
            && path.extension().and_then(|s| s.to_str()) == Some("mp4")
            && fs::metadata(&path)?.len() > 0,
        "下载结果无效"
    );
    Ok(path)
}

const FIREFOX_RETRY: &str =
    "请在「导入视频」中清除浏览器选择，再改用已登录 YouTube 的 Firefox 重试。";

fn windows_firefox_fallback(browser: YoutubeBrowser) -> &'static str {
    if cfg!(windows) && browser != YoutubeBrowser::Firefox {
        FIREFOX_RETRY
    } else {
        ""
    }
}

fn describe_browser_download_error(
    browser: Option<YoutubeBrowser>,
    error: anyhow::Error,
) -> anyhow::Error {
    let Some(browser) = browser else {
        return error;
    };
    let name = browser.label();
    let detail = error.to_string().to_ascii_lowercase();
    let fallback = windows_firefox_fallback(browser);
    // yt-dlp uses the same database-copy error for Chromium-based browsers.
    if detail.contains("could not copy chrome cookie database")
        || detail.contains("could not copy chromium cookie database")
        || detail.contains(&format!("could not copy {} cookie database", browser.id()))
    {
        anyhow::anyhow!(
            "无法读取 {name} 的 Cookie。请完全退出 {name}（包括后台进程）后重试。{fallback}"
        )
    } else if detail.contains("failed to decrypt with dpapi") {
        anyhow::anyhow!("{name} 的 Cookie 无法解密。{FIREFOX_RETRY}")
    } else if detail.contains(&format!("could not find {} cookies database", browser.id())) {
        if cfg!(windows) {
            return anyhow::anyhow!(
                "未找到 {name} 的 Cookie。请先用这台电脑的 {name} 登录 YouTube 后重试。{fallback}"
            );
        }
        anyhow::anyhow!(
            "未找到 {name} 的 Cookie。请用 {name} 登录 YouTube 后重试，也可在「导入视频」中清除浏览器选择并改用其他浏览器。"
        )
    } else {
        error
    }
}

/// A subtitle file written next to a downloaded video by yt-dlp. Prefer an
/// English track, then Chinese, then any remaining SRT/VTT track.
fn subtitle_language_tag(tag: &str) -> bool {
    let lower = tag.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "orig" | "default" | "forced" | "sdh" | "cc" | "und"
    ) {
        return true;
    }
    if let Some(rest) = lower.strip_prefix("ai-") {
        return subtitle_language_tag(rest);
    }
    let parts = lower.split('-').collect::<Vec<_>>();
    !parts.is_empty()
        && parts.len() <= 3
        && parts[0].len() >= 2
        && parts[0].len() <= 3
        && parts[0].bytes().all(|byte| byte.is_ascii_alphabetic())
        && parts[1..].iter().all(|part| {
            (1..=8).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
}

const MEDIA_EXTENSIONS: [&str; 15] = [
    "mp4", "mkv", "webm", "mov", "m4v", "avi", "flv", "ts", "m2ts", "wmv", "mpg", "mpeg", "3gp",
    "ogv", "rmvb",
];

fn sibling_media(directory: &std::path::Path, stem: &str) -> bool {
    let stem = stem.to_ascii_lowercase();
    fs::read_dir(directory)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_file())
        .any(|entry| {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            name.rsplit_once('.')
                .is_some_and(|(base, ext)| base == stem && MEDIA_EXTENSIONS.contains(&ext))
        })
}

fn subtitle_tag(video_stem: &str, file_name: &str) -> Option<String> {
    let lower = file_name.to_ascii_lowercase();
    let stem = video_stem.to_ascii_lowercase();
    let extension = lower.rsplit('.').next()?;
    if !matches!(extension, "srt" | "vtt") {
        return None;
    }
    let base = lower.strip_suffix(&format!(".{extension}"))?;
    if base == stem {
        return Some(String::new());
    }
    let tag = base.strip_prefix(&format!("{stem}."))?;
    (!tag.contains('.') && subtitle_language_tag(tag)).then(|| tag.to_string())
}

fn language_priority(tag: &str) -> u8 {
    let tag = tag.strip_prefix("ai-").unwrap_or(tag);
    let primary = tag.split('-').next().unwrap_or_default();
    if tag.is_empty() {
        0
    } else if primary == "en" {
        1
    } else if primary == "zh" {
        2
    } else {
        3
    }
}

pub fn downloaded_subtitle(video: &Path) -> Option<PathBuf> {
    let directory = video.parent()?;
    let stem = video.file_stem()?.to_str()?;
    let mut tracks = fs::read_dir(directory)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?;
            let tag = subtitle_tag(stem, name)?;
            // A file like Lesson.en.srt belongs to a sibling media file with
            // the same stem, whichever supported container it uses.
            if !tag.is_empty()
                && let Some(candidate) = path.file_stem()
                && sibling_media(directory, &candidate.to_string_lossy())
            {
                return None;
            }
            Some((path, language_priority(&tag)))
        })
        .collect::<Vec<_>>();
    tracks.sort_by_key(|(_, priority)| *priority);
    tracks.into_iter().map(|(path, _)| path).next()
}

pub fn download_youtube(root: &Path, input: &str, cancel: &Cancel) -> Result<PathBuf> {
    download_youtube_with(root, input, None, cancel)
}
pub fn download_youtube_with(
    root: &Path,
    input: &str,
    browser: Option<YoutubeBrowser>,
    cancel: &Cancel,
) -> Result<PathBuf> {
    download_youtube_cached(root, input, browser, cancel, None).map(|(path, _)| path)
}

fn download_youtube_cached(
    root: &Path,
    input: &str,
    browser: Option<YoutubeBrowser>,
    cancel: &Cancel,
    report: Option<DownloadReporter>,
) -> Result<(PathBuf, bool)> {
    #[cfg(windows)]
    if let Some(browser) = browser {
        ensure!(
            YOUTUBE_BROWSERS.contains(&browser),
            "Windows 上无法使用 {} 登录导入 YouTube。推荐使用 Firefox。",
            browser.label()
        );
    }
    let url = normalize_youtube(input)?;
    download_cached(
        root,
        DownloadCache {
            folder: VideoSource::YouTube.cache_folder(),
            stage_prefix: ".youtube-",
            noun: "YouTube",
        },
        &url,
        cancel,
        |directory| {
            if cfg!(windows) {
                check_cancel(cancel)?;
                let hint = if crate::runtime::packaged() {
                    "YouTube 导入需要可用的 Deno，请修复或重装完整的 Clarora 安装包。"
                } else {
                    "YouTube 导入需要可用的 Deno，请重新运行 npm run gpui 并确认补装。"
                };
                let deno = tool("deno").context(hint)?;
                let version = check_deno(&deno, cancel);
                check_cancel(cancel)?;
                version.context(hint)?;
            }
            download_into(
                directory,
                &url,
                browser,
                &["--socket-timeout", "30"],
                cancel,
                report,
            )
            .map_err(|error| {
                if error.to_string().contains("challenge solving failed") {
                    error.context("YouTube 的 JavaScript 挑战求解失败。请检查 Deno，并更新带有内置 EJS 脚本的官方 yt-dlp。")
                } else if let Some(browser) = browser
                    && is_video_auth_error(&error)
                {
                    let name = browser.label();
                    let steps = if browser == YoutubeBrowser::Firefox {
                        "请在 Firefox 普通窗口确认同一视频能播放，从菜单完全退出 Firefox 后再试。".into()
                    } else {
                        let fallback = windows_firefox_fallback(browser);
                        format!("请在 {name} 普通窗口确认同一视频能播放后再试。{fallback}")
                    };
                    error.context(format!("已用 {name} 重试，YouTube 仍要求验证。{steps}"))
                } else {
                    error
                }
            })
        },
    )
}
pub fn download_douyin(root: &Path, input: &str, cancel: &Cancel) -> Result<PathBuf> {
    let url = douyin::resolve(&normalize_douyin(input)?, cancel)?;
    download_cached(
        root,
        DownloadCache {
            folder: VideoSource::Douyin.cache_folder(),
            stage_prefix: ".douyin-",
            noun: "抖音",
        },
        &url,
        cancel,
        |directory| douyin::download(directory, &url, cancel),
    )
    .map(|(path, _)| path)
}
pub fn download_external_with(
    source: VideoSource,
    root: &Path,
    input: &str,
    browser: Option<YoutubeBrowser>,
    cancel: &Cancel,
) -> Result<PathBuf> {
    match source {
        VideoSource::YouTube => download_youtube_with(root, input, browser, cancel),
        VideoSource::Douyin => download_douyin(root, input, cancel),
        VideoSource::TikTok => download_tiktok(root, input, cancel),
        VideoSource::Facebook | VideoSource::Instagram | VideoSource::Weibo | VideoSource::X => {
            social::download(source, root, input, cancel)
        }
    }
}
/// Like `download_external_with`, but also reports whether this download
/// published a file using browser credentials.
pub fn download_external_reported(
    source: VideoSource,
    root: &Path,
    input: &str,
    browser: Option<YoutubeBrowser>,
    cancel: &Cancel,
) -> Result<(PathBuf, bool)> {
    if source != VideoSource::YouTube {
        return download_external_with(source, root, input, browser, cancel)
            .map(|path| (path, false));
    }
    let (path, downloaded) = download_youtube_cached(root, input, browser, cancel, None)?;
    Ok((path, browser.is_some() && downloaded))
}

/// Like `download_external_reported`, with live transfer updates for YouTube.
pub fn download_external_with_progress(
    source: VideoSource,
    root: &Path,
    input: &str,
    browser: Option<YoutubeBrowser>,
    cancel: &Cancel,
    report: impl Fn(VideoDownloadProgress) + Send + Sync + 'static,
) -> Result<(PathBuf, bool)> {
    if source != VideoSource::YouTube {
        return download_external_reported(source, root, input, browser, cancel);
    }
    let (path, downloaded) =
        download_youtube_cached(root, input, browser, cancel, Some(Arc::new(report)))?;
    Ok((path, browser.is_some() && downloaded))
}

struct DownloadCache<'a> {
    folder: &'a str,
    stage_prefix: &'a str,
    noun: &'a str,
}
fn cache_source_matches(path: &Path, url: &str) -> bool {
    let Ok(origin) = crate::video_source::Origin::parse_url(url) else {
        return false;
    };
    crate::video_source::verify_media(path, &origin) == crate::video_source::MediaEvidence::Verified
}

fn has_video_picture(probe: &Path, path: &Path, cancel: &Cancel) -> Result<bool> {
    // Uppercase V excludes attached cover art, thumbnails and still pictures.
    has_media_stream(probe, path, "V:0", cancel)
}

fn has_media_stream(probe: &Path, path: &Path, selector: &str, cancel: &Cancel) -> Result<bool> {
    let args = [
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-select_streams",
        selector,
        "-show_entries",
        "stream=index",
        "-of",
        "csv=p=0",
        "-i",
    ]
    .into_iter()
    .map(str::to_owned)
    .chain([path.to_string_lossy().into_owned()])
    .collect::<Vec<_>>();
    let output = run(probe, &args, cancel, Duration::from_secs(10))?;
    check_cancel(cancel)?;
    Ok(output
        .lines()
        .any(|line| line.trim().parse::<u32>().is_ok()))
}

fn require_video_picture(probe: &Path, path: &Path, cancel: &Cancel) -> Result<()> {
    ensure!(
        has_video_picture(probe, path, cancel)?,
        "下载结果没有可播放的视频画面，只有音频或封面。请核对原链接后重试。"
    );
    Ok(())
}

fn download_cached(
    root: &Path,
    cache: DownloadCache<'_>,
    url: &str,
    cancel: &Cancel,
    fetch: impl FnOnce(&Path) -> Result<PathBuf>,
) -> Result<(PathBuf, bool)> {
    let DownloadCache {
        folder,
        stage_prefix,
        noun,
    } = cache;
    use sha2::{Digest, Sha256};
    check_cancel(cancel)?;
    let probe = tool("ffprobe")?;
    let cache = root.join("downloads").join(folder);
    let key = hex::encode(Sha256::digest(url.as_bytes()));
    let directory = cache.join(format!("v2-{key}"));
    let reusable = |path: &Path| {
        cache_source_matches(path, url) && has_video_picture(&probe, path, cancel).unwrap_or(false)
    };
    if let Some(path) = published_video(&directory).or_else(|| legacy_video(&cache.join(key)))
        && reusable(&path)
    {
        return Ok((path.canonicalize()?, false));
    }
    check_cancel(cancel)?;
    fs::create_dir_all(&cache)?;
    let stage = tempfile::Builder::new()
        .prefix(stage_prefix)
        .tempdir_in(&cache)?;
    let path = fetch(stage.path())?;
    require_video_picture(&probe, &path, cancel)?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("视频文件名无效")?;
    fs::write(stage.path().join("completed"), name)?;
    // Coordinate publication and repair across app instances, after all network work.
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(cache.join(".publish.lock"))?;
    loop {
        ensure!(!cancel.load(Ordering::SeqCst), "已取消");
        match fs2::FileExt::try_lock_exclusive(&lock) {
            Ok(()) => break,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(25));
            }
            Err(error) => {
                return Err(error).with_context(|| format!("无法锁定{noun}视频缓存"));
            }
        }
    }
    if let Some(path) = published_video(&directory)
        && reusable(&path)
    {
        return Ok((path.canonicalize()?, false));
    }
    check_cancel(cancel)?;
    // Replace an invalid existing cache only after validating the new download.
    let retired = if directory.try_exists()? {
        let retired = tempfile::tempdir_in(&cache)?;
        fs::rename(&directory, retired.path().join("cache"))?;
        Some(retired)
    } else {
        None
    };
    // A directory rename publishes the completed video and its subtitles together.
    if let Err(error) = fs::rename(stage.path(), &directory) {
        if let Some(retired) = retired {
            let _ = fs::rename(retired.path().join("cache"), &directory);
        }
        return Err(error).with_context(|| format!("无法保存{noun}视频缓存"));
    }
    drop(lock);
    drop(retired);
    Ok((directory.join(name).canonicalize()?, true))
}

fn published_video(directory: &Path) -> Option<PathBuf> {
    let name = fs::read_to_string(directory.join("completed")).ok()?;
    let file = Path::new(&name);
    if file.file_name()?.to_str()? != name {
        return None;
    }
    let path = directory.join(file);
    cached_video_file(&path).then_some(path)
}

fn legacy_video(directory: &Path) -> Option<PathBuf> {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .find_map(|entry| {
            let path = entry.path();
            let stem = path.file_stem()?.to_str()?;
            // yt-dlp's intermediate video has a format suffix after the video ID.
            (stem.ends_with(']') && cached_video_file(&path)).then_some(path)
        })
}

fn cached_video_file(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()) == Some("mp4")
        && fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

fn interrupted_video_download(error: &anyhow::Error) -> bool {
    error.to_string().split(['\r', '\n']).any(|line| {
        let line = line.to_ascii_lowercase();
        if line.contains("error: content too short (expected ") {
            return true;
        }
        (line.contains("[download] got error:") || line.contains("unable to download video data:"))
            && [
                "unexpected_eof_while_reading",
                "eof occurred in violation of protocol",
                "timed out",
                "connection reset",
                "remote end closed connection",
                "incompleteread",
                " bytes read",
                " bytes, expected ",
            ]
            .iter()
            .any(|reason| line.contains(reason))
    })
}

pub fn download(root: &Path, input: &str, cancel: &Cancel) -> Result<PathBuf> {
    let url = normalize_bilibili(input)?;
    let probe = tool("ffprobe")?;
    let download = |options: &[&str]| {
        let directory = root.join("downloads").join(crate::data::id());
        let path = download_into(&directory, &url, None, options, cancel, None)?;
        if let Err(error) = require_video_picture(&probe, &path, cancel) {
            let _ = fs::remove_dir_all(&directory);
            return Err(error);
        }
        Ok(path)
    };
    let mut options = vec![
        "--socket-timeout",
        "15",
        "--retry-sleep",
        "http:linear=1::1",
        "--retry-sleep",
        "fragment:linear=1::1",
    ];
    match download(&options) {
        Err(error) if interrupted_video_download(&error) => {
            ensure!(!cancel.load(Ordering::SeqCst), "已取消");
            options.extend(["--format-sort", "res:720"]);
            download(&options).context("B 站视频流连接中断，切换画质后仍未完成下载")
        }
        result => result,
    }
}
fn is_audio_only_source(source: &Path) -> bool {
    source
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "mp3" | "m4a" | "wav" | "flac" | "ogg" | "opus" | "aac" | "wma"
            )
        })
}

fn audio_clip_args(source: &Path, destination: &Path, start: f64, duration: f64) -> Vec<String> {
    let is_mp3 = source
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp3"));
    let src = source.to_string_lossy().into_owned();
    let dst = destination.to_string_lossy().into_owned();
    if is_mp3 {
        // VBR MP3 without a Xing seek table can drift under pure input seeking.
        // Hybrid seek jumps within 3s before the target, then decodes precisely
        // so long podcasts clip in ~150ms instead of decoding from 00:00.
        const MP3_PRE_SEEK_GUARD: f64 = 3.0;
        if start > MP3_PRE_SEEK_GUARD {
            return vec![
                "-nostdin".into(),
                "-v".into(),
                "error".into(),
                "-y".into(),
                "-ss".into(),
                format!("{:.3}", start - MP3_PRE_SEEK_GUARD),
                "-i".into(),
                src,
                "-ss".into(),
                format!("{MP3_PRE_SEEK_GUARD:.3}"),
                "-t".into(),
                format!("{duration:.3}"),
                "-vn".into(),
                "-c:a".into(),
                "aac".into(),
                dst,
            ];
        }
        return vec![
            "-nostdin".into(),
            "-v".into(),
            "error".into(),
            "-y".into(),
            "-i".into(),
            src,
            "-ss".into(),
            format!("{start:.3}"),
            "-t".into(),
            format!("{duration:.3}"),
            "-vn".into(),
            "-c:a".into(),
            "aac".into(),
            dst,
        ];
    }
    // Indexed audio containers (m4a, mp4, wav, flac, ogg, opus) seek accurately
    // with `-ss` before `-i`.
    vec![
        "-nostdin".into(),
        "-v".into(),
        "error".into(),
        "-y".into(),
        "-ss".into(),
        format!("{start:.3}"),
        "-i".into(),
        src,
        "-t".into(),
        format!("{duration:.3}"),
        "-vn".into(),
        "-c:a".into(),
        "aac".into(),
        dst,
    ]
}

pub fn clip(
    source: &Path,
    destination: &Path,
    start: f64,
    end: f64,
    cancel: &Cancel,
) -> Result<()> {
    ensure!(
        start.is_finite() && end.is_finite() && start >= 0. && end > start,
        "请先设置有效 A/B 范围"
    );
    let args: Vec<String> = if is_audio_only_source(source) {
        audio_clip_args(source, destination, start, end - start)
    } else {
        vec![
            "-nostdin".into(),
            "-v".into(),
            "error".into(),
            "-y".into(),
            "-ss".into(),
            start.to_string(),
            "-i".into(),
            source.to_string_lossy().into(),
            "-t".into(),
            (end - start).to_string(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "veryfast".into(),
            "-c:a".into(),
            "aac".into(),
            destination.to_string_lossy().into(),
        ]
    };
    if let Err(e) = run(&tool("ffmpeg")?, &args, cancel, Duration::from_secs(600)) {
        let _ = fs::remove_file(destination);
        return Err(e);
    }
    ensure!(fs::metadata(destination)?.len() > 0, "导出片段为空");
    Ok(())
}

#[cfg(test)]
mod clip_tests {
    use super::*;

    #[test]
    fn audio_clip_uses_fast_seek_for_m4a_and_hybrid_seek_for_mp3() {
        let dst = Path::new("/tmp/out.mp4");
        let m4a = audio_clip_args(Path::new("/tmp/merged.m4a"), dst, 43.25, 3.5);
        let ss_pos = m4a.iter().position(|a| a == "-ss").unwrap();
        let i_pos = m4a.iter().position(|a| a == "-i").unwrap();
        assert!(ss_pos < i_pos, "m4a should put -ss before -i: {m4a:?}");
        assert_eq!(m4a[ss_pos + 1], "43.250");

        let mp3_far = audio_clip_args(Path::new("/tmp/podcast.mp3"), dst, 43.25, 3.5);
        let ss_positions: Vec<_> = mp3_far
            .iter()
            .enumerate()
            .filter_map(|(idx, a)| (a == "-ss").then_some(idx))
            .collect();
        let i_pos = mp3_far.iter().position(|a| a == "-i").unwrap();
        assert_eq!(
            ss_positions.len(),
            2,
            "far mp3 should hybrid seek: {mp3_far:?}"
        );
        assert!(ss_positions[0] < i_pos && ss_positions[1] > i_pos);
        assert_eq!(mp3_far[ss_positions[0] + 1], "40.250");
        assert_eq!(mp3_far[ss_positions[1] + 1], "3.000");

        let mp3_near = audio_clip_args(Path::new("/tmp/podcast.mp3"), dst, 1.5, 2.0);
        let ss_pos = mp3_near.iter().position(|a| a == "-ss").unwrap();
        let i_pos = mp3_near.iter().position(|a| a == "-i").unwrap();
        assert!(
            ss_pos > i_pos,
            "near mp3 should decode from 0: {mp3_near:?}"
        );
    }
}
