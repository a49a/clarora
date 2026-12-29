//! Curated English YouTube channels (official free Atom RSS), yt-dlp keyword
//! search, and in-app streaming preview URL resolution before downloading.
pub mod domestic;
use crate::{
    audio_discover,
    process::{self, Cancel, YoutubeBrowser},
    subtitles, web_doc,
};
use anyhow::{Context, Result, ensure};
use quick_xml::{Reader, events::Event};
use serde_json::Value;
use std::{io::Read, sync::atomic::Ordering, time::Duration};

const USER_AGENT: &str = concat!("Clarora/", env!("CARGO_PKG_VERSION"), " (+youtube-rss)");
const MAX_FEED_BYTES: usize = 2 * 1024 * 1024;
const MAX_CHANNEL_VIDEOS: usize = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    All,
    Toefl,
    Learning,
}

impl Category {
    pub const ALL: [Self; 3] = [Self::All, Self::Toefl, Self::Learning];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部精选",
            Self::Toefl => "托福 / 科普讲座",
            Self::Learning => "英语学习 / 口语",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubtitleSupport {
    /// Channel regularly publishes official human English + Chinese subtitles.
    Bilingual,
    /// Channel regularly publishes official human English subtitles.
    English,
    /// Only select episodes include official human subtitles.
    Partial,
}

impl SubtitleSupport {
    pub fn channel_label(self) -> &'static str {
        match self {
            Self::Bilingual => "官方中英字幕",
            Self::English => "官方英文字幕",
            Self::Partial => "部分含官方字幕",
        }
    }

    pub fn item_hint(self) -> Option<&'static str> {
        match self {
            Self::Bilingual => Some("常含中英字幕"),
            Self::English => Some("常含英文字幕"),
            Self::Partial => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetectedSubtitles {
    Bilingual,
    English,
    AutoOnly,
    None,
}

impl DetectedSubtitles {
    pub fn label(self) -> &'static str {
        match self {
            Self::Bilingual => "自带中英字幕",
            Self::English => "自带英文字幕",
            Self::AutoOnly => "仅自动字幕",
            Self::None => "无官方字幕",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoChannel {
    pub title: String,
    pub channel_id: String,
    pub category: Category,
    pub level: String,
    pub subtitles: SubtitleSupport,
    pub summary: String,
}

impl VideoChannel {
    pub fn feed_url(&self) -> String {
        format!(
            "https://www.youtube.com/feeds/videos.xml?channel_id={}",
            self.channel_id
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoItem {
    pub video_id: String,
    pub title: String,
    pub channel: String,
    pub watch_url: String,
    pub duration_seconds: Option<u32>,
    pub published: String,
    pub summary: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelFeed {
    pub feed_url: String,
    pub channel_title: String,
    pub channel_subtitles: Option<SubtitleSupport>,
    pub videos: Vec<VideoItem>,
}

#[derive(Clone, Debug)]
pub struct PreviewStream {
    pub watch_url: String,
    pub title: String,
    pub stream_url: String,
    pub http_proxy: Option<String>,
    pub detected_subs: DetectedSubtitles,
    pub en_sub_url: Option<String>,
    pub zh_sub_url: Option<String>,
}

struct CuratedChannelSpec {
    title: &'static str,
    channel_id: &'static str,
    category: Category,
    level: &'static str,
    subtitles: SubtitleSupport,
    summary: &'static str,
}

const CURATED_CHANNELS: &[CuratedChannelSpec] = &[
    // TOEFL / Academic & Science
    CuratedChannelSpec {
        title: "TED-Ed",
        channel_id: "UCsooa4yRKGN_zEE8iknghZA",
        category: Category::Toefl,
        level: "托福首选 · 5 分钟",
        subtitles: SubtitleSupport::Bilingual,
        summary: "精良动画讲解科学、历史与人文问题，语速清晰，最贴近托福讲座。",
    },
    CuratedChannelSpec {
        title: "Kurzgesagt – In a Nutshell",
        channel_id: "UCsXVk37bltHxD1rDPwtNM8Q",
        category: Category::Toefl,
        level: "学术科普 · 10 分钟",
        subtitles: SubtitleSupport::Bilingual,
        summary: "高质量动画科普，天文/生物/物理学术表达密集，配音极其清晰。",
    },
    CuratedChannelSpec {
        title: "CrashCourse",
        channel_id: "UCX6b17PVsYBQ0ip5gyeme-Q",
        category: Category::Toefl,
        level: "大学微课 · 全学科",
        subtitles: SubtitleSupport::English,
        summary: "涵盖生物、心理、天文、历史与经济的系统大学入门课程。",
    },
    CuratedChannelSpec {
        title: "Vox",
        channel_id: "UCLXo7UDZvByw2ixzpQCufnA",
        category: Category::Toefl,
        level: "社科 / 文化解读",
        subtitles: SubtitleSupport::English,
        summary: "用数据与视觉拆解社会现象、设计与国际议题，逻辑结构清晰。",
    },
    CuratedChannelSpec {
        title: "Veritasium",
        channel_id: "UCHnyfMqiRRG1u-2MsSQLbXA",
        category: Category::Toefl,
        level: "进阶物理 / 工程",
        subtitles: SubtitleSupport::English,
        summary: "硬核实验与科学思维探讨，适合高阶听力与学术论证训练。",
    },
    CuratedChannelSpec {
        title: "TED",
        channel_id: "UCAuUUnT6oDeKwE6v1NGQxug",
        category: Category::Toefl,
        level: "主题演讲 · 多口音",
        subtitles: SubtitleSupport::Bilingual,
        summary: "全球学者与实践者的主题演讲，训练主旨概括与长篇专注力。",
    },
    CuratedChannelSpec {
        title: "National Geographic",
        channel_id: "UCpVm7bg6pXKo1Pr6k5kxG9A",
        category: Category::Toefl,
        level: "自然 / 地理纪录",
        subtitles: SubtitleSupport::Partial,
        summary: "自然生态、地质与考古短片，高频覆盖托福自然科学题材。",
    },
    // English Learning & Everyday Speaking
    CuratedChannelSpec {
        title: "BBC Learning English",
        channel_id: "UCHaHD477h-FeBbVh9Sh7syA",
        category: Category::Learning,
        level: "入门–中级 · 英音",
        subtitles: SubtitleSupport::English,
        summary: "BBC 官方英语学习短片，发音标准、词汇与语法点明确。",
    },
    CuratedChannelSpec {
        title: "English with Lucy",
        channel_id: "UCz4tgANd4yy8Oe0iXCdSWfA",
        category: Category::Learning,
        level: "日常表达 · 英音",
        subtitles: SubtitleSupport::English,
        summary: "实用地道英式表达、自然发音与中高级进阶精讲。",
    },
    CuratedChannelSpec {
        title: "Speak English With Vanessa",
        channel_id: "UCxJGMJbjokfnr2-s4_RXPxQ",
        category: Category::Learning,
        level: "日常对话 · 美音",
        subtitles: SubtitleSupport::English,
        summary: "自然生活美语场景对话与高频习语讲解，语速友好。",
    },
    CuratedChannelSpec {
        title: "Rachel's English",
        channel_id: "UCvn_XCl_mgQmt3sD753zdJA",
        category: Category::Learning,
        level: "美音连读 / 纠音",
        subtitles: SubtitleSupport::English,
        summary: "深度拆解美式连读、弱读与真实对话语音细节，精听跟读利器。",
    },
];

pub fn curated_channels(category: Category) -> Vec<VideoChannel> {
    CURATED_CHANNELS
        .iter()
        .filter(|spec| category == Category::All || spec.category == category)
        .map(|spec| VideoChannel {
            title: spec.title.to_string(),
            channel_id: spec.channel_id.to_string(),
            category: spec.category,
            level: spec.level.to_string(),
            subtitles: spec.subtitles,
            summary: spec.summary.to_string(),
        })
        .collect()
}

fn check_cancel(cancel: &Cancel) -> Result<()> {
    ensure!(!cancel.load(Ordering::SeqCst), "已取消");
    Ok(())
}

fn read_bounded(mut reader: impl Read, limit: usize, cancel: &Cancel) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        check_cancel(cancel)?;
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        ensure!(out.len() + n <= limit, "频道内容过大，已中止读取");
        out.extend_from_slice(&buf[..n]);
    }
    Ok(out)
}

fn format_date(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(trimmed) {
        return dt.format("%Y-%m-%d").to_string();
    }
    trimmed.chars().take(10).collect()
}

fn clean_summary(raw: &str) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let head: String = chars.by_ref().take(160).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

/// Parse YouTube's official Atom XML feed (`https://www.youtube.com/feeds/videos.xml?channel_id=...`).
pub fn parse_youtube_atom_feed(
    xml: &str,
    feed_url: &str,
    fallback_channel: &str,
    limit: usize,
) -> Result<ChannelFeed> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut channel_title = String::new();
    let mut videos = Vec::new();

    let mut in_entry = false;
    let mut active_tag: Option<String> = None;
    let mut text_buf = String::new();

    let mut entry_id = String::new();
    let mut entry_title = String::new();
    let mut entry_author = String::new();
    let mut entry_link = String::new();
    let mut entry_pub = String::new();
    let mut entry_desc = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                if tag == "entry" {
                    in_entry = true;
                    active_tag = None;
                    text_buf.clear();
                    entry_id.clear();
                    entry_title.clear();
                    entry_author.clear();
                    entry_link.clear();
                    entry_pub.clear();
                    entry_desc.clear();
                } else if in_entry {
                    if tag == "link" && entry_link.is_empty() {
                        let mut href = String::new();
                        let mut rel = String::new();
                        for attr in e.attributes().flatten() {
                            let key =
                                String::from_utf8_lossy(attr.key.as_ref()).to_ascii_lowercase();
                            if let Ok(val) = attr.unescape_value() {
                                if key == "href" {
                                    href = val.trim().to_string();
                                } else if key == "rel" {
                                    rel = val.trim().to_ascii_lowercase();
                                }
                            }
                        }
                        if (rel.is_empty() || rel == "alternate") && !href.is_empty() {
                            entry_link = href;
                        }
                    } else if matches!(
                        tag.as_str(),
                        "yt:videoid" | "title" | "name" | "published" | "media:description"
                    ) {
                        active_tag = Some(tag);
                        text_buf.clear();
                    }
                } else if tag == "title" && channel_title.is_empty() {
                    active_tag = Some(tag);
                    text_buf.clear();
                }
            }
            Ok(Event::Empty(e)) => {
                if in_entry {
                    let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                    if tag == "link" && entry_link.is_empty() {
                        let mut href = String::new();
                        let mut rel = String::new();
                        for attr in e.attributes().flatten() {
                            let key =
                                String::from_utf8_lossy(attr.key.as_ref()).to_ascii_lowercase();
                            if let Ok(val) = attr.unescape_value() {
                                if key == "href" {
                                    href = val.trim().to_string();
                                } else if key == "rel" {
                                    rel = val.trim().to_ascii_lowercase();
                                }
                            }
                        }
                        if (rel.is_empty() || rel == "alternate") && !href.is_empty() {
                            entry_link = href;
                        }
                    }
                }
            }
            Ok(Event::Text(e)) => {
                if active_tag.is_some()
                    && let Ok(text) = e.decode()
                {
                    text_buf.push_str(&text);
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if active_tag.is_some() {
                    if let Ok(Some(ch)) = e.resolve_char_ref() {
                        text_buf.push(ch);
                    } else if let Ok(name) = e.decode() {
                        match name.as_ref() {
                            "amp" => text_buf.push('&'),
                            "lt" => text_buf.push('<'),
                            "gt" => text_buf.push('>'),
                            "quot" => text_buf.push('"'),
                            "apos" => text_buf.push('\''),
                            "nbsp" => text_buf.push(' '),
                            _ => {}
                        }
                    }
                }
            }
            Ok(Event::CData(e)) => {
                if active_tag.is_some() {
                    text_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
                }
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                if tag == "entry" {
                    if in_entry && videos.len() < limit && !entry_id.trim().is_empty() {
                        let vid = entry_id.trim().to_string();
                        let watch_url = if audio_discover::looks_like_url(&entry_link) {
                            entry_link.clone()
                        } else {
                            format!("https://www.youtube.com/watch?v={vid}")
                        };
                        let channel = if !entry_author.trim().is_empty() {
                            entry_author.trim().to_string()
                        } else if !channel_title.is_empty() {
                            channel_title.clone()
                        } else {
                            fallback_channel.to_string()
                        };
                        videos.push(VideoItem {
                            video_id: vid,
                            title: if entry_title.trim().is_empty() {
                                "Untitled Video".to_string()
                            } else {
                                entry_title.trim().to_string()
                            },
                            channel,
                            watch_url,
                            duration_seconds: None,
                            published: format_date(&entry_pub),
                            summary: clean_summary(&entry_desc),
                        });
                    }
                    in_entry = false;
                    active_tag = None;
                    text_buf.clear();
                } else if active_tag.as_deref() == Some(tag.as_str()) {
                    let val = text_buf.trim().to_string();
                    if in_entry {
                        match tag.as_str() {
                            "yt:videoid" if entry_id.is_empty() => entry_id = val,
                            "title" if entry_title.is_empty() => entry_title = val,
                            "name" if entry_author.is_empty() => entry_author = val,
                            "published" if entry_pub.is_empty() => entry_pub = val,
                            "media:description" if entry_desc.is_empty() => entry_desc = val,
                            _ => {}
                        }
                    } else if tag == "title" && channel_title.is_empty() {
                        channel_title = val;
                    }
                    active_tag = None;
                    text_buf.clear();
                }
            }
            Ok(Event::Eof) => break,
            Err(error) => return Err(anyhow::anyhow!("解析频道 RSS 失败：{error}")),
            _ => {}
        }
    }

    ensure!(!videos.is_empty(), "该频道暂时没有可浏览的视频");
    Ok(ChannelFeed {
        feed_url: feed_url.to_string(),
        channel_title: if channel_title.is_empty() {
            fallback_channel.to_string()
        } else {
            channel_title
        },
        channel_subtitles: None,
        videos,
    })
}

/// Parse newline-delimited JSON emitted by `yt-dlp --flat-playlist --dump-json ytsearchN:...`.
pub fn parse_ytdlp_search_jsonl(stdout: &str) -> Vec<VideoItem> {
    let mut items = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let Some(video_id) = value
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if !seen.insert(video_id.to_string()) {
            continue;
        }
        let watch_url = value
            .get("webpage_url")
            .or_else(|| value.get("url"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|u| audio_discover::looks_like_url(u))
            .map(str::to_string)
            .unwrap_or_else(|| format!("https://www.youtube.com/watch?v={video_id}"));
        let title = value
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Untitled Video")
            .to_string();
        let channel = value
            .get("channel")
            .or_else(|| value.get("uploader"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        let duration_seconds = value
            .get("duration")
            .and_then(Value::as_f64)
            .filter(|d| d.is_finite() && *d > 0.)
            .map(|d| d.round() as u32);
        let summary = value
            .get("description")
            .and_then(Value::as_str)
            .map(clean_summary)
            .unwrap_or_default();
        items.push(VideoItem {
            video_id: video_id.to_string(),
            title,
            channel,
            watch_url,
            duration_seconds,
            published: String::new(),
            summary,
        });
    }
    items
}

pub fn fetch_channel_videos(channel: &VideoChannel, cancel: &Cancel) -> Result<ChannelFeed> {
    check_cancel(cancel)?;
    let url = channel.feed_url();
    let parsed = web_doc::validate_web_url(&url)?;
    let client = web_doc::safe_http_client_with(USER_AGENT, 5)?;
    let response = client
        .get(parsed)
        .send()
        .context("读取 YouTube 频道列表失败，请检查网络或系统代理")?;
    ensure!(
        response.status().is_success(),
        "YouTube 频道 RSS 返回错误状态：{}",
        response.status()
    );
    let bytes = read_bounded(response, MAX_FEED_BYTES, cancel)?;
    let xml = String::from_utf8_lossy(&bytes);
    let mut feed = parse_youtube_atom_feed(&xml, &url, &channel.title, MAX_CHANNEL_VIDEOS)?;
    feed.channel_subtitles = Some(channel.subtitles);
    Ok(feed)
}

pub fn search_youtube_videos(query: &str, cancel: &Cancel) -> Result<Vec<VideoItem>> {
    check_cancel(cancel)?;
    let trimmed = query.trim();
    ensure!(!trimmed.is_empty(), "请输入英文搜索关键词");
    let yt = process::tool("yt-dlp")?;
    let spec = format!("ytsearch10:{trimmed}");
    let stdout = process::run(
        &yt,
        &[
            "--flat-playlist".into(),
            "--dump-json".into(),
            "--no-warnings".into(),
            spec,
        ],
        cancel,
        Duration::from_secs(30),
    )
    .context("YouTube 关键词检索失败，请检查网络、代理或 yt-dlp")?;
    let items = parse_ytdlp_search_jsonl(&stdout);
    ensure!(!items.is_empty(), "没有搜索到相关视频，换个英文关键词试试");
    Ok(items)
}

fn is_lang(code: &str, prefix: &str) -> bool {
    let lower = code.trim().to_ascii_lowercase();
    lower == prefix
        || lower.starts_with(&format!("{prefix}-"))
        || lower.starts_with(&format!("{prefix}_"))
}

fn pick_subtitle_url(
    subs_obj: Option<&serde_json::Map<String, Value>>,
    lang_prefix: &str,
) -> Option<String> {
    let map = subs_obj?;
    // Prefer exact code (e.g. "en", "zh-Hans", "zh-CN") before other variants.
    let mut keys: Vec<&String> = map.keys().filter(|k| is_lang(k, lang_prefix)).collect();
    keys.sort_by_key(|k| {
        let lower = k.to_ascii_lowercase();
        if lower == lang_prefix || lower == "zh-hans" || lower == "zh-cn" {
            0
        } else {
            1
        }
    });
    for key in keys {
        let Some(entries) = map.get(key).and_then(Value::as_array) else {
            continue;
        };
        for preferred_ext in ["vtt", "srt"] {
            if let Some(url) = entries.iter().find_map(|entry| {
                let ext = entry.get("ext").and_then(Value::as_str)?;
                let url = entry.get("url").and_then(Value::as_str)?;
                (ext.eq_ignore_ascii_case(preferred_ext) && audio_discover::looks_like_url(url))
                    .then(|| url.to_string())
            }) {
                return Some(url);
            }
        }
    }
    None
}

/// Merge Chinese translation lines onto English cues by strongest time overlap.
pub fn merge_bilingual_cues(
    mut en_cues: Vec<subtitles::Cue>,
    zh_cues: &[subtitles::Cue],
) -> Vec<subtitles::Cue> {
    if zh_cues.is_empty() {
        return en_cues;
    }
    for cue in &mut en_cues {
        let mut best: Option<(f64, &str)> = None;
        for zh in zh_cues {
            let overlap = cue.end.min(zh.end) - cue.start.max(zh.start);
            if overlap > 0.05 && best.is_none_or(|(b, _)| overlap > b) {
                best = Some((overlap, zh.text.trim()));
            }
        }
        if let Some((_, zh_text)) = best
            && !zh_text.is_empty()
            && !cue.text.contains(zh_text)
        {
            cue.text = format!("{}\n{}", cue.text.trim(), zh_text);
        }
    }
    en_cues
}

fn fetch_subtitle_cues(url: &str, cancel: &Cancel) -> Vec<subtitles::Cue> {
    let result = (|| -> Result<Vec<subtitles::Cue>> {
        check_cancel(cancel)?;
        let parsed = web_doc::validate_web_url(url)?;
        let client = web_doc::safe_http_client_with(USER_AGENT, 4)?;
        let resp = client.get(parsed).send()?;
        ensure!(resp.status().is_success(), "字幕状态 {}", resp.status());
        let bytes = read_bounded(resp, MAX_FEED_BYTES, cancel)?;
        let body = String::from_utf8_lossy(&bytes);
        Ok(subtitles::parse(&body))
    })();
    result.unwrap_or_default()
}

/// Parse `yt-dlp --dump-single-json` output to extract both the playable
/// preview stream URL and the video's live subtitle tracks.
pub fn parse_preview_stream_json(
    stdout: &str,
    watch_url: &str,
    fallback_title: &str,
    http_proxy: Option<String>,
) -> Result<PreviewStream> {
    let json_line = stdout
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with('{'))
        .context("未能解析试看视频元数据")?;
    let value: Value = serde_json::from_str(json_line).context("试看视频元数据不是有效 JSON")?;
    let stream_url = value
        .get("url")
        .and_then(Value::as_str)
        .filter(|u| audio_discover::looks_like_url(u))
        .or_else(|| {
            value
                .get("requested_formats")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .and_then(|fmt| fmt.get("url"))
                .and_then(Value::as_str)
                .filter(|u| audio_discover::looks_like_url(u))
        })
        .context("未能解析出可试看的视频流地址")?
        .to_string();
    let _ = web_doc::validate_web_url(&stream_url)?;

    let subs_obj = value.get("subtitles").and_then(Value::as_object);
    let has_manual_en = subs_obj.is_some_and(|map| {
        map.iter()
            .any(|(k, v)| is_lang(k, "en") && v.as_array().is_none_or(|a| !a.is_empty()))
    });
    let has_manual_zh = subs_obj.is_some_and(|map| {
        map.iter()
            .any(|(k, v)| is_lang(k, "zh") && v.as_array().is_none_or(|a| !a.is_empty()))
    });
    let has_auto_en = value
        .get("automatic_captions")
        .and_then(Value::as_object)
        .is_some_and(|map| map.keys().any(|k| is_lang(k, "en")));
    let detected_subs = if has_manual_en && has_manual_zh {
        DetectedSubtitles::Bilingual
    } else if has_manual_en {
        DetectedSubtitles::English
    } else if has_auto_en {
        DetectedSubtitles::AutoOnly
    } else {
        DetectedSubtitles::None
    };

    let en_sub_url = pick_subtitle_url(subs_obj, "en");
    let zh_sub_url = pick_subtitle_url(subs_obj, "zh");

    let title = value
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or(fallback_title)
        .to_string();

    Ok(PreviewStream {
        watch_url: watch_url.to_string(),
        title,
        stream_url,
        http_proxy,
        detected_subs,
        en_sub_url,
        zh_sub_url,
    })
}

/// Resolve a progressive 360p/480p stream URL and real subtitle track flags
/// via `yt-dlp --dump-single-json` so the built-in video player can stream-preview
/// (with official subtitles when available) without downloading to disk.
pub fn resolve_preview_stream(
    watch_url: &str,
    title: &str,
    browser: Option<YoutubeBrowser>,
    cancel: &Cancel,
) -> Result<PreviewStream> {
    check_cancel(cancel)?;
    let parsed = web_doc::validate_web_url(watch_url)?;
    if domestic::bili(watch_url) || domestic::daily_article(watch_url) {
        return domestic::resolve(watch_url, title, cancel);
    }
    let yt = process::tool("yt-dlp")?;
    let mut args = vec![
        "--no-playlist".into(),
        "--no-warnings".into(),
        "-f".into(),
        "best[ext=mp4][height<=480]/best[height<=480]/best".into(),
        "--dump-single-json".into(),
    ];
    if let Some(browser) = browser {
        args.push("--cookies-from-browser".into());
        args.push(browser.id().into());
    }
    args.push(parsed.as_str().into());
    let stdout = process::run(&yt, &args, cancel, Duration::from_secs(30))
        .context("解析试看视频流失败，可直接点击「浏览器」预览或更新 yt-dlp")?;
    parse_preview_stream_json(
        &stdout,
        parsed.as_str(),
        title,
        audio_discover::system_http_proxy(),
    )
}

pub fn fetch_preview_subtitles(
    en: Option<&str>,
    zh: Option<&str>,
    cancel: &Cancel,
) -> Vec<subtitles::Cue> {
    let fetch = |url: &str| fetch_subtitle_cues(url, cancel);
    let english = en.map(fetch).unwrap_or_default();
    if check_cancel(cancel).is_err() {
        return Vec::new();
    }
    let chinese = zh.map(fetch).unwrap_or_default();
    if english.is_empty() {
        chinese
    } else {
        merge_bilingual_cues(english, &chinese)
    }
}

/// Localhost-only test helper for real HTTP YouTube Atom RSS E2E testing.
pub fn fetch_channel_local_fixture(feed_url: &str, cancel: &Cancel) -> Result<ChannelFeed> {
    let parsed = url::Url::parse(feed_url).context("本地夹具链接无效")?;
    let loopback = match parsed.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(name)) => name == "localhost",
        None => false,
    };
    ensure!(
        parsed.scheme() == "http" && loopback,
        "本地夹具仅允许 loopback http 地址"
    );
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()?;
    let response = client.get(feed_url).send()?;
    ensure!(response.status().is_success(), "状态 {}", response.status());
    let bytes = read_bounded(response, MAX_FEED_BYTES, cancel)?;
    let xml = String::from_utf8_lossy(&bytes);
    parse_youtube_atom_feed(&xml, feed_url, "Fixture Channel", MAX_CHANNEL_VIDEOS)
}
