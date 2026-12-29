use super::*;
use std::sync::LazyLock;

pub const DAILY: &str = "https://www.chinadaily.com.cn/video";
static DAILY_LINKS_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r#"(?is)<h4[^>]*>\s*<a[^>]*href="(?:https:)?//www\.chinadaily\.com\.cn(/a/[\w/]+\.html)"[^>]*>([^<]+)</a>"#,
    )
    .expect("valid China Daily links regex")
});
static DAILY_HLS_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r#"(?:https:)?(//v-hls\.chinadaily\.com\.cn/stream/[\w./-]+\.m3u8)"#)
        .expect("valid China Daily HLS regex")
});

fn decode_html_entities(text: &str) -> String {
    text.trim()
        .replace("&amp;", "&")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
}
pub fn daily_article(url: &str) -> bool {
    url.starts_with("https://www.chinadaily.com.cn/a/")
}
pub fn bili(url: &str) -> bool {
    url.starts_with("https://www.bilibili.com/video/")
}

fn page(url: &str, cancel: &Cancel) -> Result<String> {
    check_cancel(cancel)?;
    let client = web_doc::safe_http_client_with("Mozilla/5.0 Clarora-GPUI", 5)?;
    let response = client
        .get(web_doc::validate_web_url(url)?)
        .header(
            "Referer",
            if url.contains("bilibili.com/") {
                "https://www.bilibili.com/"
            } else {
                DAILY
            },
        )
        .send()?
        .error_for_status()?;
    Ok(String::from_utf8_lossy(&read_bounded(response, MAX_FEED_BYTES, cancel)?).into_owned())
}

pub fn episodes(url: &str, name: &str, cancel: &Cancel) -> Result<ChannelFeed> {
    let mut videos = Vec::new();
    if url == DAILY {
        let html = page(url, cancel)?;
        for m in DAILY_LINKS_RE.captures_iter(&html).take(MAX_CHANNEL_VIDEOS) {
            videos.push(VideoItem {
                video_id: m[1].into(),
                title: decode_html_entities(&m[2]),
                watch_url: format!("https://www.chinadaily.com.cn{}", &m[1]),
                channel: name.into(),
                published: String::new(),
                duration_seconds: None,
                summary: String::new(),
            });
        }
    } else {
        ensure!(bili(url), "不支持的视频来源");
        let series = crate::bilibili::fetch(url, cancel)?;
        for (i, part) in series.parts.iter().enumerate() {
            let watch_url = series.url(i)?;
            videos.push(VideoItem {
                video_id: watch_url.clone(),
                title: part.title.clone(),
                watch_url,
                channel: name.into(),
                published: String::new(),
                duration_seconds: Some(part.duration as u32),
                summary: String::new(),
            });
        }
    }
    ensure!(!videos.is_empty(), "没有可播放的分集，请在浏览器查看原站");
    Ok(ChannelFeed {
        feed_url: url.into(),
        channel_title: name.into(),
        videos,
        channel_subtitles: None,
    })
}

fn bili_url(url: &str, cancel: &Cancel) -> Result<String> {
    let normalized = process::normalize_bilibili(url)?;
    let parsed = url::Url::parse(&normalized)?;
    let id = parsed
        .path()
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .context("缺少视频编号")?;
    let part = parsed
        .query_pairs()
        .find(|(k, _)| k == "p")
        .map(|(_, v)| v.parse::<usize>())
        .transpose()?
        .unwrap_or(1);
    let info: Value = serde_json::from_str(&page(
        &format!("https://api.bilibili.com/x/web-interface/view?bvid={id}"),
        cancel,
    )?)?;
    if let Some(code) = info["code"].as_i64()
        && code != 0
    {
        let msg = info["message"].as_str().unwrap_or("接口拒绝访问");
        anyhow::bail!("B 站接口返回错误（{code}）：{msg}");
    }
    let cid = info["data"]["pages"][part.saturating_sub(1)]["cid"]
        .as_u64()
        .context("分集不可用")?;
    let data: Value = serde_json::from_str(&page(
        &format!(
            "https://api.bilibili.com/x/player/playurl?bvid={id}&cid={cid}&qn=32&fnval=1&platform=html5"
        ),
        cancel,
    )?)?;
    if let Some(code) = data["code"].as_i64()
        && code != 0
    {
        let msg = data["message"].as_str().unwrap_or("视频流不可用");
        anyhow::bail!("B 站试看受限（{code}）：{msg}");
    }
    let segments = data["data"]["durl"]
        .as_array()
        .context("没有可公开试看的视频流")?;
    ensure!(
        segments.len() == 1,
        "此分集暂不支持连续试看，请在浏览器打开"
    );
    Ok(segments[0]["url"].as_str().context("缺少播放地址")?.into())
}

pub(super) fn resolve(url: &str, title: &str, cancel: &Cancel) -> Result<PreviewStream> {
    let stream_url = if bili(url) {
        bili_url(url, cancel)?
    } else {
        ensure!(daily_article(url), "不支持的视频网页");
        let html = page(url, cancel)?;
        let m = DAILY_HLS_RE
            .captures(&html)
            .context("未找到中国日报公开视频流")?;
        format!("https:{}", &m[1])
    };
    let parsed = web_doc::validate_web_url(&stream_url)?;
    ensure!(parsed.scheme() == "https", "视频来源未使用 HTTPS");
    check_cancel(cancel)?;
    Ok(PreviewStream {
        watch_url: url.into(),
        title: title.into(),
        stream_url,
        // Domestic sources (Bilibili / China Daily) should connect directly so
        // an overseas proxy used for YouTube/AI does not geo-block playback.
        http_proxy: None,
        detected_subs: DetectedSubtitles::None,
        en_sub_url: None,
        zh_sub_url: None,
    })
}

pub fn import_daily(
    root: &std::path::Path,
    url: &str,
    title: &str,
    cancel: &Cancel,
) -> Result<std::path::PathBuf> {
    use sha2::{Digest, Sha256};
    ensure!(daily_article(url), "需要中国日报视频链接");
    check_cancel(cancel)?;
    let dir = root
        .join("downloads")
        .join("china-daily")
        .join(format!("{:x}", Sha256::digest(url.as_bytes())));
    std::fs::create_dir_all(&dir)?;
    let title = audio_discover::sanitize_episode_name(title);
    let name = title.chars().take(64).collect::<String>();
    let path = dir.join(format!("中国日报 · {name}.mp4"));
    if path.is_file() {
        return Ok(path);
    }
    let source = resolve(url, title.as_str(), cancel)?;
    let parsed_stream = web_doc::validate_web_url(&source.stream_url)?;
    ensure!(
        parsed_stream.host_str() == Some("v-hls.chinadaily.com.cn"),
        "视频流域名不在白名单内"
    );
    let staging = tempfile::tempdir_in(&dir)?;
    let file = staging.path().join("video.mp4");
    let target = file.to_str().context("下载路径无效")?.to_owned();
    process::run(
        &process::tool("ffmpeg")?,
        &[
            "-nostdin",
            "-v",
            "error",
            "-xerror",
            "-protocol_whitelist",
            "https,tls,tcp,crypto,hls",
            "-i",
            &source.stream_url,
            "-map",
            "0:v:0",
            "-map",
            "0:a:0",
            "-c",
            "copy",
            "-movflags",
            "+faststart",
            &target,
        ]
        .map(String::from),
        cancel,
        Duration::from_secs(1800),
    )
    .context("中国日报视频下载失败")?;
    let streams = process::run(
        &process::tool("ffprobe")?,
        &[
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type",
            "-of",
            "csv=p=0",
            &target,
        ]
        .map(String::from),
        cancel,
        Duration::from_secs(30),
    )?;
    ensure!(
        streams.lines().any(|s| s.trim() == "video")
            && streams.lines().any(|s| s.trim() == "audio"),
        "视频缺少画面或音轨"
    );
    check_cancel(cancel)?;
    std::fs::rename(file, &path)?;
    Ok(path)
}
