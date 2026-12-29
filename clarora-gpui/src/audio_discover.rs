//! Curated English podcast recommendations, Apple Podcasts RSS search,
//! RSS episode parsing (including Podcasting 2.0 transcripts), and safe
//! episode download/import into the local listening library.
use crate::{
    data::{Library, text},
    process::Cancel,
    subtitles, web_doc,
};
use anyhow::{Context, Result, ensure};
use quick_xml::{Reader, events::Event};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::Duration,
};

const USER_AGENT: &str = concat!("Clarora/", env!("CARGO_PKG_VERSION"), " (+podcast-rss)");
const ITUNES_SEARCH_URL: &str = "https://itunes.apple.com/search";
const MAX_FEED_BYTES: usize = 4 * 1024 * 1024;
const MAX_STREAM_FEED_BYTES: usize = 16 * 1024 * 1024;
const MAX_COVER_FEED_HEAD_BYTES: usize = 96 * 1024;
const MAX_COVER_BYTES: usize = 2 * 1024 * 1024;
const MAX_TRANSCRIPT_BYTES: usize = 8 * 1024 * 1024;
const MAX_AUDIO_BYTES: usize = 200 * 1024 * 1024;
const PREVIEW_CLIP_BYTES: usize = 768 * 1024;
const MAX_EPISODES: usize = 25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    All,
    Toefl,
    Learning,
    Daily,
}

impl Category {
    pub const ALL: [Self; 4] = [Self::All, Self::Toefl, Self::Learning, Self::Daily];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部推荐",
            Self::Toefl => "托福 / 学术",
            Self::Learning => "短精听 / 学习",
            Self::Daily => "日常 / 真实播客",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PodcastShow {
    pub title: String,
    pub author: String,
    pub feed_url: String,
    pub artwork_url: Option<String>,
    pub category: Category,
    pub level: String,
    pub typical_duration: String,
    pub has_official_transcript: bool,
    pub summary: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PodcastEpisode {
    pub web_url: Option<String>,
    pub guid: String,
    pub title: String,
    pub audio_url: String,
    pub audio_mime: String,
    pub duration_seconds: Option<u32>,
    pub published: String,
    pub summary: String,
    pub transcript_url: Option<String>,
    pub transcript_ext: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedResult {
    pub show_link: String,
    pub feed_url: String,
    pub show_title: String,
    pub show_author: String,
    pub show_summary: String,
    pub artwork_url: Option<String>,
    pub episodes: Vec<PodcastEpisode>,
}

#[derive(Clone, Debug)]
pub struct ImportedEpisode {
    pub group_id: String,
    pub group_name: String,
    pub audio_id: String,
    pub audio_name: String,
    pub audio_url: String,
    pub subtitle_imported: bool,
    pub subtitle_note: Option<String>,
}

struct CuratedSpec {
    title: &'static str,
    author: &'static str,
    feed_url: &'static str,
    category: Category,
    level: &'static str,
    typical_duration: &'static str,
    has_official_transcript: bool,
    summary: &'static str,
}

const CURATED: &[CuratedSpec] = &[
    // Learning / Short listening
    CuratedSpec {
        title: "Down to Business English",
        author: "Skip Montreux, Dez Morgan & Samantha Vega",
        feed_url: "https://downtobusinessenglish.com/rss.xml",
        category: Category::Learning,
        level: "职场精听",
        typical_duration: "15–30 分钟",
        has_official_transcript: true,
        summary: "围绕真实商业新闻展开讨论并拆解地道职场表达，每集自带官方 VTT 字幕。",
    },
    CuratedSpec {
        title: "Kids Learning Lab",
        author: "Kids Learning Lab",
        feed_url: "https://anchor.fm/s/d1b8e6fc/podcast/rss",
        category: Category::Learning,
        level: "入门–中级 · 短科普",
        typical_duration: "2–13 分钟",
        has_official_transcript: true,
        summary: "用清晰易懂的英文讲科学、历史与自然现象，篇幅短小且自带官方 SRT 字幕。",
    },
    CuratedSpec {
        title: "A Phrasal Verb a Day",
        author: "Learn English",
        feed_url: "https://rss.libsyn.com/shows/101314/destinations/535402.xml",
        category: Category::Learning,
        level: "入门–中级",
        typical_duration: "约 2 分钟",
        has_official_transcript: false,
        summary: "每天一个短语动词，例句集中，适合碎片精听与积累 Skill。",
    },
    CuratedSpec {
        title: "Grammar Girl",
        author: "Quick and Dirty Tips",
        feed_url: "https://feeds.simplecast.com/54nAGcIl",
        category: Category::Learning,
        level: "中级–进阶",
        typical_duration: "5–15 分钟",
        has_official_transcript: false,
        summary: "简明拆解英语语法、易混词与写作表达，适合精听积累 Skill。",
    },
    CuratedSpec {
        title: "Speak English with ESLPod",
        author: "ESL Podcast",
        feed_url: "https://www.eslpod.com/feed.xml",
        category: Category::Learning,
        level: "入门友好",
        typical_duration: "10–15 分钟",
        has_official_transcript: false,
        summary: "慢速清晰美音对话与逐句解释，新手无压力起步。",
    },
    CuratedSpec {
        title: "Business English Pod",
        author: "Business English Pod",
        feed_url: "https://feeds.feedburner.com/BusinessEnglishPod",
        category: Category::Learning,
        level: "实用职场",
        typical_duration: "10–15 分钟",
        has_official_transcript: false,
        summary: "会议、谈判、汇报与邮件沟通场景精讲，表达结构清晰。",
    },
    // TOEFL / Academic
    CuratedSpec {
        title: "Inner Cosmos with David Eagleman",
        author: "iHeartPodcasts",
        feed_url: "https://www.omnycontent.com/d/playlist/e73c998e-6e60-432f-8610-ae210140c5b1/534dc725-2971-42a1-b1bf-afaa0107416e/bee00526-7528-4581-b6b6-afaa01083a3d/podcast.rss",
        category: Category::Toefl,
        level: "托福 / 神经科学",
        typical_duration: "35–60 分钟",
        has_official_transcript: true,
        summary: "斯坦福神经科学家讲解大脑、认知与心理学，贴合托福生物与心理讲座，自带官方 SRT 字幕。",
    },
    CuratedSpec {
        title: "ScienceStuff",
        author: "iHeartPodcasts",
        feed_url: "https://www.omnycontent.com/d/playlist/e73c998e-6e60-432f-8610-ae210140c5b1/cd3a03ee-0899-478b-a26a-b28e0149e547/285bd8ba-ef5e-40da-89a1-b28e0149eeb9/podcast.rss",
        category: Category::Toefl,
        level: "托福 / 综合科普",
        typical_duration: "30–40 分钟",
        has_official_transcript: true,
        summary: "生动解答生物、物理、地球与医学科学问题，每集自带官方 SRT 字幕。",
    },
    CuratedSpec {
        title: "Stuff You Should Know",
        author: "iHeartPodcasts",
        feed_url: "https://www.omnycontent.com/d/playlist/e73c998e-6e60-432f-8610-ae210140c5b1/a91018a4-ea4f-4130-bf55-ae270180c327/44710ecc-10bb-48d1-93c7-ae270180c33e/podcast.rss",
        category: Category::Toefl,
        level: "进阶 / 科普",
        typical_duration: "35–50 分钟",
        has_official_transcript: true,
        summary: "百科式双人自然对话科普，涵盖历史、自然与科技常识，每集自带官方 SRT 字幕。",
    },
    CuratedSpec {
        title: "NPR Short Wave",
        author: "NPR",
        feed_url: "https://feeds.npr.org/510351/podcast.xml",
        category: Category::Toefl,
        level: "托福 / 学术",
        typical_duration: "10–15 分钟",
        has_official_transcript: false,
        summary: "每日科学发现短播客，生物/天文/环境题材高度贴合托福讲座。",
    },
    CuratedSpec {
        title: "TED Talks Daily",
        author: "TED",
        feed_url: "https://feeds.feedburner.com/TEDTalks_audio",
        category: Category::Toefl,
        level: "托福 / 演讲",
        typical_duration: "8–18 分钟",
        has_official_transcript: false,
        summary: "结构清晰的主题演讲，适合训练学术讲座主旨抓取与笔记。",
    },
    CuratedSpec {
        title: "NPR Planet Money",
        author: "NPR",
        feed_url: "https://feeds.npr.org/510289/podcast.xml",
        category: Category::Toefl,
        level: "托福 / 社科",
        typical_duration: "15–25 分钟",
        has_official_transcript: false,
        summary: "用故事讲经济与社会现象，贴合托福社科与商业题材。",
    },
    CuratedSpec {
        title: "Hidden Brain",
        author: "Hidden Brain Media",
        feed_url: "https://feeds.simplecast.com/kwWc0lhf",
        category: Category::Toefl,
        level: "进阶 / 心理",
        typical_duration: "30–50 分钟",
        has_official_transcript: false,
        summary: "心理学与人类行为深度探讨，学术词汇与论证逻辑密集。",
    },
    CuratedSpec {
        title: "99% Invisible",
        author: "SiriusXM Podcasts",
        feed_url: "https://feeds.simplecast.com/BqbsxVfO",
        category: Category::Toefl,
        level: "托福 / 人文",
        typical_duration: "25–40 分钟",
        has_official_transcript: false,
        summary: "建筑、城市设计与历史背后的故事，贴合托福艺术与建筑讲座。",
    },
    // Daily / Authentic Podcasts
    CuratedSpec {
        title: "The Psychology of your 20s",
        author: "iHeartPodcasts",
        feed_url: "https://www.omnycontent.com/d/playlist/e73c998e-6e60-432f-8610-ae210140c5b1/bc44988a-a82a-4291-ab8b-afdd01187fa8/39e2f432-53df-43b8-a7b9-afdd01187fc4/podcast.rss",
        category: Category::Daily,
        level: "日常心理 / 真实语速",
        typical_duration: "40–55 分钟",
        has_official_transcript: true,
        summary: "结合心理学聊日常人际关系、习惯与成长困惑，表达自然实用，每集自带官方 SRT 字幕。",
    },
    CuratedSpec {
        title: "All Ears English",
        author: "Lindsay McMahon & Michelle Kaplan",
        feed_url: "https://feeds.megaphone.fm/allearsenglish",
        category: Category::Daily,
        level: "日常口语",
        typical_duration: "12–18 分钟",
        has_official_transcript: false,
        summary: "高频地道美式日常对话与场景表达，贴近真实交流。",
    },
    CuratedSpec {
        title: "Culips Everyday English",
        author: "Culips ESL",
        feed_url: "https://esl.culips.com/feed/podcast/",
        category: Category::Daily,
        level: "中级日常",
        typical_duration: "15–25 分钟",
        has_official_transcript: false,
        summary: "真实生活场景对话与口语惯用语讲解，语速适中。",
    },
    CuratedSpec {
        title: "Luke's English Podcast",
        author: "Luke Thompson",
        feed_url: "https://feeds.acast.com/public/shows/62b0ada25c7ea10012f541cb",
        category: Category::Daily,
        level: "中高级 / 英音",
        typical_duration: "30–60 分钟",
        has_official_transcript: false,
        summary: "自然幽默的英式独白与访谈，适合练长听力耐力与语感。",
    },
    CuratedSpec {
        title: "NPR Up First",
        author: "NPR",
        feed_url: "https://feeds.npr.org/510318/podcast.xml",
        category: Category::Daily,
        level: "真实新闻",
        typical_duration: "12–15 分钟",
        has_official_transcript: false,
        summary: "每日三大国际与美国新闻速览，信息密度高、节奏利落。",
    },
];

pub fn curated_shows(category: Category) -> Vec<PodcastShow> {
    CURATED
        .iter()
        .filter(|spec| category == Category::All || spec.category == category)
        .map(|spec| PodcastShow {
            title: spec.title.to_string(),
            author: spec.author.to_string(),
            feed_url: spec.feed_url.to_string(),
            artwork_url: None,
            category: spec.category,
            level: spec.level.to_string(),
            typical_duration: spec.typical_duration.to_string(),
            has_official_transcript: spec.has_official_transcript,
            summary: spec.summary.to_string(),
        })
        .collect()
}

pub fn looks_like_url(input: &str) -> bool {
    let trimmed = input.trim();
    trimmed.starts_with("http://") || trimmed.starts_with("https://")
}

pub fn format_duration(seconds: u32) -> String {
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            (seconds % 3600) / 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

pub fn parse_duration_seconds(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(secs) = trimmed.parse::<f64>()
        && secs.is_finite()
        && secs > 0.
    {
        return Some(secs.round() as u32);
    }
    let parts = trimmed
        .split(':')
        .map(|part| part.trim().parse::<u32>().ok())
        .collect::<Option<Vec<_>>>()?;
    match parts.as_slice() {
        [m, s] => Some(m.saturating_mul(60).saturating_add(*s)),
        [h, m, s] => Some(
            h.saturating_mul(3600)
                .saturating_add(m.saturating_mul(60))
                .saturating_add(*s),
        ),
        _ => None,
    }
}

pub fn sanitize_episode_name(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|ch| match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\r' | '\n' | '\t' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = collapsed.chars().take(100).collect();
    out = out.trim().trim_matches('.').trim().to_string();
    if out.is_empty() {
        "Podcast Episode".to_string()
    } else {
        out
    }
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
        ensure!(out.len() + n <= limit, "远端内容过大，已中止下载");
        out.extend_from_slice(&buf[..n]);
    }
    Ok(out)
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len().min(256));
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    let decoded = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ");
    let collapsed = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let truncated: String = chars.by_ref().take(180).collect();
    if chars.next().is_some() {
        format!("{truncated}…")
    } else {
        truncated
    }
}

fn format_pub_date(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(dt) = chrono::DateTime::parse_from_rfc2822(trimmed) {
        return dt.format("%Y-%m-%d").to_string();
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(trimmed) {
        return dt.format("%Y-%m-%d").to_string();
    }
    trimmed.chars().take(16).collect()
}

pub fn parse_itunes_search_json(body: &str) -> Result<Vec<PodcastShow>> {
    let value: Value = serde_json::from_str(body).context("播客搜索结果不是有效 JSON")?;
    let results = value
        .get("results")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut shows = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for item in results {
        let Some(feed_url) = item
            .get("feedUrl")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|url| looks_like_url(url))
        else {
            continue;
        };
        if !seen.insert(feed_url.to_string()) {
            continue;
        }
        let title = item
            .get("collectionName")
            .or_else(|| item.get("trackName"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("未命名播客")
            .to_string();
        let author = item
            .get("artistName")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        let genre = item
            .get("primaryGenreName")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("播客")
            .to_string();
        let count = item
            .get("trackCount")
            .and_then(Value::as_u64)
            .map(|n| format!("{n} 集"))
            .unwrap_or_default();
        let artwork_url = item
            .get("artworkUrl600")
            .or_else(|| item.get("artworkUrl100"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|url| looks_like_url(url))
            .map(str::to_string);
        shows.push(PodcastShow {
            title,
            author,
            feed_url: feed_url.to_string(),
            artwork_url,
            category: Category::All,
            level: genre,
            typical_duration: count,
            has_official_transcript: false,
            summary: String::new(),
        });
    }
    Ok(shows)
}

fn transcript_ext_for(url: &str, mime: &str) -> Option<&'static str> {
    let mime = mime.to_ascii_lowercase();
    let path = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    if mime.contains("subrip") || mime.contains("application/srt") || path.ends_with(".srt") {
        Some("srt")
    } else if mime.contains("vtt") || path.ends_with(".vtt") {
        Some("vtt")
    } else {
        None
    }
}

fn is_audio_enclosure(url: &str, mime: &str) -> bool {
    let mime = mime.to_ascii_lowercase();
    if mime.starts_with("audio/") {
        return true;
    }
    if mime.starts_with("video/") || mime.starts_with("image/") || mime.starts_with("text/") {
        return false;
    }
    let path = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    [".mp3", ".m4a", ".aac", ".ogg", ".opus", ".wav", ".flac"]
        .iter()
        .any(|ext| path.ends_with(ext))
}

struct CancellableBoundedReader<'a, R> {
    inner: R,
    remaining: usize,
    cancel: &'a Cancel,
}

impl<R: Read> Read for CancellableBoundedReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.load(Ordering::SeqCst) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "已取消",
            ));
        }
        if self.remaining == 0 {
            return Err(std::io::Error::other("远端 RSS 内容过大，已中止读取"));
        }
        let want = buf.len().min(self.remaining);
        let n = self.inner.read(&mut buf[..want])?;
        self.remaining -= n;
        Ok(n)
    }
}

/// Parse an RSS 2.0 podcast XML feed into show metadata and playable episodes.
pub fn parse_rss_feed(xml: &str, feed_url: &str, limit: usize) -> Result<FeedResult> {
    let cancel = crate::process::cancel_token();
    parse_rss_feed_reader(Cursor::new(xml.as_bytes()), feed_url, limit, &cancel)
}

/// Stream-parse an RSS 2.0 podcast feed and stop reading the underlying stream
/// as soon as `limit` playable episodes have been collected. This keeps large
/// multi-year podcast feeds (10+ MB) fast and bounded in memory.
fn parse_rss_feed_reader<R: BufRead>(
    input: R,
    feed_url: &str,
    limit: usize,
    cancel: &Cancel,
) -> Result<FeedResult> {
    let mut reader = Reader::from_reader(input);
    reader.config_mut().trim_text(false);
    let mut xml_buf = Vec::with_capacity(8 * 1024);

    let mut show_link = String::new();
    let mut ep_link = None;
    let mut parents = Vec::<String>::new();
    let mut show_title = String::new();
    let mut show_author = String::new();
    let mut show_summary = String::new();
    let mut show_artwork_url: Option<String> = None;
    let mut episodes = Vec::new();

    let mut in_item = false;
    let mut active_tag: Option<String> = None;
    let mut text_buf = String::new();

    let mut ep_guid = String::new();
    let mut ep_title = String::new();
    let mut ep_audio_url = String::new();
    let mut ep_audio_mime = String::new();
    let mut ep_duration: Option<u32> = None;
    let mut ep_pub = String::new();
    let mut ep_summary = String::new();
    let mut ep_transcript_url: Option<String> = None;
    let mut ep_transcript_ext: Option<String> = None;

    let mut finish_item = |web_url: Option<String>,
                           ep_guid: &mut String,
                           ep_title: &mut String,
                           ep_audio_url: &mut String,
                           ep_audio_mime: &mut String,
                           ep_duration: &mut Option<u32>,
                           ep_pub: &mut String,
                           ep_summary: &mut String,
                           ep_transcript_url: &mut Option<String>,
                           ep_transcript_ext: &mut Option<String>| {
        if episodes.len() < limit && looks_like_url(ep_audio_url) {
            let guid = if ep_guid.trim().is_empty() {
                ep_audio_url.clone()
            } else {
                ep_guid.trim().to_string()
            };
            let title = if ep_title.trim().is_empty() {
                "Untitled Episode".to_string()
            } else {
                ep_title.trim().to_string()
            };
            episodes.push(PodcastEpisode {
                web_url,
                guid,
                title,
                audio_url: ep_audio_url.trim().to_string(),
                audio_mime: ep_audio_mime.trim().to_string(),
                duration_seconds: *ep_duration,
                published: format_pub_date(ep_pub),
                summary: strip_html_tags(ep_summary),
                transcript_url: ep_transcript_url.take(),
                transcript_ext: ep_transcript_ext.take(),
            });
        }
        ep_guid.clear();
        ep_title.clear();
        ep_audio_url.clear();
        ep_audio_mime.clear();
        *ep_duration = None;
        ep_pub.clear();
        ep_summary.clear();
        *ep_transcript_url = None;
        *ep_transcript_ext = None;
        episodes.len() >= limit
    };

    let extract_item_attrs = |tag: &str,
                              e: &quick_xml::events::BytesStart<'_>,
                              ep_audio_url: &mut String,
                              ep_audio_mime: &mut String,
                              ep_transcript_url: &mut Option<String>,
                              ep_transcript_ext: &mut Option<String>| {
        let lower = tag.to_ascii_lowercase();
        let mut url = String::new();
        let mut mime = String::new();
        for attr in e.attributes().flatten() {
            let key = String::from_utf8_lossy(attr.key.as_ref()).to_ascii_lowercase();
            if let Ok(val) = attr.unescape_value() {
                if key == "url" || key == "href" {
                    url = val.trim().to_string();
                } else if key == "type" {
                    mime = val.trim().to_string();
                }
            }
        }
        if (lower == "enclosure" || lower.ends_with(":content"))
            && ep_audio_url.is_empty()
            && looks_like_url(&url)
            && is_audio_enclosure(&url, &mime)
        {
            *ep_audio_url = url;
            *ep_audio_mime = mime;
        } else if lower.ends_with(":transcript")
            && looks_like_url(&url)
            && let Some(ext) = transcript_ext_for(&url, &mime)
        {
            // Prefer SRT over VTT if a feed declares multiple transcript links.
            let prefer = ep_transcript_ext.as_deref() != Some("srt");
            if prefer {
                *ep_transcript_url = Some(url);
                *ep_transcript_ext = Some(ext.to_string());
            }
        }
    };

    loop {
        check_cancel(cancel)?;
        xml_buf.clear();
        match reader.read_event_into(&mut xml_buf) {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                let direct_link = tag == "link"
                    && matches!(
                        parents.last().map(String::as_str),
                        Some("channel" | "item" | "entry")
                    );
                parents.push(tag.clone());
                if direct_link {
                    active_tag = Some(tag);
                    text_buf.clear();
                } else if tag == "item" || tag == "entry" {
                    in_item = true;
                    active_tag = None;
                    text_buf.clear();
                } else if in_item {
                    extract_item_attrs(
                        &tag,
                        &e,
                        &mut ep_audio_url,
                        &mut ep_audio_mime,
                        &mut ep_transcript_url,
                        &mut ep_transcript_ext,
                    );
                    if matches!(
                        tag.as_str(),
                        "title"
                            | "guid"
                            | "id"
                            | "pubdate"
                            | "published"
                            | "updated"
                            | "description"
                            | "summary"
                            | "itunes:duration"
                            | "itunes:summary"
                            | "itunes:subtitle"
                    ) {
                        active_tag = Some(tag);
                        text_buf.clear();
                    }
                } else if !in_item && tag == "itunes:image" && show_artwork_url.is_none() {
                    for attr in e.attributes().flatten() {
                        let key = String::from_utf8_lossy(attr.key.as_ref()).to_ascii_lowercase();
                        if key == "href"
                            && let Ok(val) = attr.unescape_value()
                            && looks_like_url(val.trim())
                        {
                            show_artwork_url = Some(val.trim().to_string());
                            break;
                        }
                    }
                } else if (!in_item
                    && tag == "url"
                    && parents.len() >= 2
                    && parents[parents.len() - 2] == "image")
                    || matches!(
                        tag.as_str(),
                        "title" | "itunes:author" | "author" | "description" | "itunes:summary"
                    )
                {
                    active_tag = Some(tag);
                    text_buf.clear();
                }
            }
            Ok(Event::Empty(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                if in_item {
                    extract_item_attrs(
                        &tag,
                        &e,
                        &mut ep_audio_url,
                        &mut ep_audio_mime,
                        &mut ep_transcript_url,
                        &mut ep_transcript_ext,
                    );
                } else if tag == "itunes:image" && show_artwork_url.is_none() {
                    for attr in e.attributes().flatten() {
                        let key = String::from_utf8_lossy(attr.key.as_ref()).to_ascii_lowercase();
                        if key == "href"
                            && let Ok(val) = attr.unescape_value()
                            && looks_like_url(val.trim())
                        {
                            show_artwork_url = Some(val.trim().to_string());
                            break;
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
                parents.pop();
                if tag == "item" || tag == "entry" {
                    let reached_limit = if in_item {
                        finish_item(
                            ep_link.take(),
                            &mut ep_guid,
                            &mut ep_title,
                            &mut ep_audio_url,
                            &mut ep_audio_mime,
                            &mut ep_duration,
                            &mut ep_pub,
                            &mut ep_summary,
                            &mut ep_transcript_url,
                            &mut ep_transcript_ext,
                        )
                    } else {
                        false
                    };
                    in_item = false;
                    active_tag = None;
                    text_buf.clear();
                    if reached_limit {
                        break;
                    }
                } else if active_tag.as_deref() == Some(tag.as_str()) {
                    let val = text_buf.trim().to_string();
                    if in_item {
                        match tag.as_str() {
                            "link" if looks_like_url(&val) => ep_link = Some(val),
                            "title" if ep_title.is_empty() => ep_title = val,
                            "guid" | "id" if ep_guid.is_empty() => ep_guid = val,
                            "pubdate" | "published" | "updated" if ep_pub.is_empty() => {
                                ep_pub = val
                            }
                            "itunes:duration" if ep_duration.is_none() => {
                                ep_duration = parse_duration_seconds(&val)
                            }
                            "description" | "summary" | "itunes:summary" | "itunes:subtitle"
                                if ep_summary.is_empty() =>
                            {
                                ep_summary = val
                            }
                            _ => {}
                        }
                    } else {
                        match tag.as_str() {
                            "link" if looks_like_url(&val) => show_link = val,
                            "title" if show_title.is_empty() => show_title = val,
                            "itunes:author" | "author" if show_author.is_empty() => {
                                show_author = val
                            }
                            "description" | "itunes:summary" if show_summary.is_empty() => {
                                show_summary = strip_html_tags(&val)
                            }
                            "url" if show_artwork_url.is_none() && looks_like_url(&val) => {
                                show_artwork_url = Some(val)
                            }
                            _ => {}
                        }
                    }
                    active_tag = None;
                    text_buf.clear();
                }
            }
            Ok(Event::Eof) => break,
            Err(error) => return Err(anyhow::anyhow!("解析 RSS XML 失败：{error}")),
            _ => {}
        }
    }

    ensure!(!episodes.is_empty(), "该 RSS 中没有找到可播放的音频单集");
    Ok(FeedResult {
        show_link,
        feed_url: feed_url.to_string(),
        show_title: if show_title.is_empty() {
            "播客节目".to_string()
        } else {
            show_title
        },
        show_author,
        show_summary,
        artwork_url: show_artwork_url,
        episodes,
    })
}

fn cover_cache_path(cache_dir: &Path, feed_url: &str) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(feed_url.as_bytes());
    let digest = format!("{:x}", hasher.finalize());
    cache_dir.join(format!("{}.img", &digest[..24]))
}

/// Read an already cached podcast cover from disk without touching the network.
pub fn load_cached_cover(cache_dir: &Path, feed_url: &str) -> Option<Vec<u8>> {
    let path = cover_cache_path(cache_dir, feed_url);
    let meta = fs::metadata(&path).ok()?;
    if meta.len() == 0 || meta.len() > MAX_COVER_BYTES as u64 {
        return None;
    }
    fs::read(&path).ok()
}

/// Extract just the channel artwork URL from the beginning of an RSS feed,
/// stopping as soon as `<itunes:image>` / `<image><url>` or the first `<item>`
/// is seen.
fn sniff_feed_artwork_url(
    client: &reqwest::blocking::Client,
    feed_url: &str,
    cancel: &Cancel,
) -> Option<String> {
    let parsed = web_doc::validate_web_url(feed_url).ok()?;
    let response = client.get(parsed).send().ok()?;
    if !response.status().is_success() {
        return None;
    }
    let bounded = CancellableBoundedReader {
        inner: response,
        remaining: MAX_COVER_FEED_HEAD_BYTES,
        cancel,
    };
    let mut reader = Reader::from_reader(BufReader::new(bounded));
    reader.config_mut().trim_text(false);
    let mut xml_buf = Vec::with_capacity(4 * 1024);
    let mut parents = Vec::<String>::new();
    let mut in_image_url = false;
    let mut url_text = String::new();
    loop {
        if cancel.load(Ordering::SeqCst) {
            return None;
        }
        xml_buf.clear();
        match reader.read_event_into(&mut xml_buf) {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                if tag == "item" || tag == "entry" {
                    return None;
                }
                if tag == "itunes:image" {
                    for attr in e.attributes().flatten() {
                        let key = String::from_utf8_lossy(attr.key.as_ref()).to_ascii_lowercase();
                        if key == "href"
                            && let Ok(val) = attr.unescape_value()
                            && looks_like_url(val.trim())
                        {
                            return Some(val.trim().to_string());
                        }
                    }
                }
                parents.push(tag.clone());
                if tag == "url" && parents.len() >= 2 && parents[parents.len() - 2] == "image" {
                    in_image_url = true;
                    url_text.clear();
                }
            }
            Ok(Event::Empty(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                if tag == "itunes:image" {
                    for attr in e.attributes().flatten() {
                        let key = String::from_utf8_lossy(attr.key.as_ref()).to_ascii_lowercase();
                        if key == "href"
                            && let Ok(val) = attr.unescape_value()
                            && looks_like_url(val.trim())
                        {
                            return Some(val.trim().to_string());
                        }
                    }
                }
            }
            Ok(Event::Text(e)) if in_image_url => {
                if let Ok(text) = e.decode() {
                    url_text.push_str(&text);
                }
            }
            Ok(Event::CData(e)) if in_image_url => {
                url_text.push_str(&String::from_utf8_lossy(e.as_ref()));
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                parents.pop();
                if in_image_url && tag == "url" {
                    in_image_url = false;
                    let candidate = url_text.trim();
                    if looks_like_url(candidate) {
                        return Some(candidate.to_string());
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
    }
}

/// Fetch a podcast cover image (using a known artwork URL or sniffing the RSS
/// channel header) and persist it into `cache_dir` for instant future loads.
pub fn fetch_or_load_cover(
    cache_dir: &Path,
    feed_url: &str,
    artwork_url: Option<&str>,
    cancel: &Cancel,
) -> Result<Vec<u8>> {
    check_cancel(cancel)?;
    if let Some(cached) = load_cached_cover(cache_dir, feed_url) {
        return Ok(cached);
    }
    let client = web_doc::safe_http_client_with(USER_AGENT, 5)?;
    let target = match artwork_url.filter(|url| looks_like_url(url)) {
        Some(url) => url.to_string(),
        None => sniff_feed_artwork_url(&client, feed_url, cancel)
            .ok_or_else(|| anyhow::anyhow!("未找到播客封面地址"))?,
    };
    let parsed = web_doc::validate_web_url(&target)?;
    let response = client.get(parsed).send().context("下载播客封面失败")?;
    ensure!(
        response.status().is_success(),
        "播客封面返回错误状态：{}",
        response.status()
    );
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    ensure!(
        content_type.is_empty()
            || content_type.starts_with("image/")
            || content_type.starts_with("application/octet-stream"),
        "远端封面不是图片类型：{content_type}"
    );
    let bytes = read_bounded(response, MAX_COVER_BYTES, cancel)?;
    ensure!(!bytes.is_empty(), "远端封面为空");
    if fs::create_dir_all(cache_dir).is_ok() {
        let dest = cover_cache_path(cache_dir, feed_url);
        let tmp = dest.with_extension("tmp");
        if fs::write(&tmp, &bytes).is_ok() {
            let _ = fs::rename(&tmp, &dest);
            prune_cover_cache(cache_dir, 128);
        }
    }
    Ok(bytes)
}

fn prune_cover_cache(cache_dir: &Path, max_files: usize) {
    let Ok(entries) = fs::read_dir(cache_dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("img") {
                return None;
            }
            let modified = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::UNIX_EPOCH);
            Some((modified, path))
        })
        .collect();
    if files.len() <= max_files {
        return;
    }
    files.sort_by_key(|(modified, _)| *modified);
    let drop_count = files.len().saturating_sub(max_files);
    for (_, path) in files.into_iter().take(drop_count) {
        let _ = fs::remove_file(path);
    }
}

pub fn search_podcasts(query: &str, cancel: &Cancel) -> Result<Vec<PodcastShow>> {
    check_cancel(cancel)?;
    let trimmed = query.trim();
    ensure!(!trimmed.is_empty(), "请输入播客关键词或 RSS 链接");
    let mut url = url::Url::parse(ITUNES_SEARCH_URL)?;
    url.query_pairs_mut()
        .append_pair("media", "podcast")
        .append_pair("entity", "podcast")
        .append_pair("limit", "20")
        .append_pair("term", trimmed);
    let client = web_doc::safe_http_client_with(USER_AGENT, 5)?;
    let response = client
        .get(url)
        .send()
        .context("连接播客检索服务失败，请检查网络或代理设置")?;
    ensure!(
        response.status().is_success(),
        "播客检索服务返回错误状态：{}",
        response.status()
    );
    let bytes = read_bounded(response, MAX_FEED_BYTES, cancel)?;
    let body = String::from_utf8(bytes).context("播客检索响应不是有效 UTF-8")?;
    parse_itunes_search_json(&body)
}

pub fn fetch_feed_episodes(feed_url: &str, cancel: &Cancel) -> Result<FeedResult> {
    check_cancel(cancel)?;
    let parsed = web_doc::validate_web_url(feed_url)?;
    let client = web_doc::safe_http_client_with(USER_AGENT, 5)?;
    fetch_feed_with_client(&client, parsed.as_str(), cancel)
}

fn fetch_feed_with_client(
    client: &reqwest::blocking::Client,
    feed_url: &str,
    cancel: &Cancel,
) -> Result<FeedResult> {
    let response = client
        .get(feed_url)
        .send()
        .context("读取播客 RSS 失败，请检查网络或代理设置")?;
    ensure!(
        response.status().is_success(),
        "播客 RSS 返回错误状态：{}",
        response.status()
    );
    let bounded = CancellableBoundedReader {
        inner: response,
        remaining: MAX_STREAM_FEED_BYTES,
        cancel,
    };
    parse_rss_feed_reader(BufReader::new(bounded), feed_url, MAX_EPISODES, cancel)
}

fn audio_extension_for(url: &str, content_type: &str, fallback_mime: &str) -> &'static str {
    let ct = if content_type.is_empty() {
        fallback_mime
    } else {
        content_type
    }
    .to_ascii_lowercase();
    if ct.contains("mpeg") || ct.contains("mp3") {
        return "mp3";
    }
    if ct.contains("mp4") || ct.contains("m4a") || ct.contains("aac") {
        return "m4a";
    }
    if ct.contains("ogg") || ct.contains("opus") {
        return "ogg";
    }
    if ct.contains("wav") {
        return "wav";
    }
    if ct.contains("flac") {
        return "flac";
    }
    let path = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    for ext in ["mp3", "m4a", "aac", "ogg", "opus", "wav", "flac"] {
        if path.ends_with(&format!(".{ext}")) {
            return ext;
        }
    }
    "mp3"
}

fn unique_audio_name(db: &rusqlite::Connection, group_id: &str, base: &str) -> Result<String> {
    let mut query = db.prepare("SELECT name FROM listening_audios WHERE practice_id=?")?;
    let existing = query
        .query_map([group_id], |row| {
            Ok(row.get::<_, String>(0)?.trim().to_lowercase())
        })?
        .collect::<rusqlite::Result<std::collections::HashSet<_>>>()?;
    let candidate = sanitize_episode_name(base);
    if !existing.contains(&candidate.to_lowercase()) {
        return Ok(candidate);
    }
    for n in 2..=999 {
        let next = format!("{candidate} ({n})");
        if !existing.contains(&next.to_lowercase()) {
            return Ok(next);
        }
    }
    Ok(format!("{candidate}-{}", &crate::data::id()[..6]))
}

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn download_episode_with_client(
    lib: &Library,
    client: &reqwest::blocking::Client,
    show_title: &str,
    target_group_id: Option<&str>,
    episode: &PodcastEpisode,
    cancel: &Cancel,
) -> Result<ImportedEpisode> {
    check_cancel(cancel)?;
    let target_group_id = target_group_id.filter(|id| !id.is_empty());
    let group_name = if let Some(gid) = target_group_id {
        lib.list("listening_practices")?
            .into_iter()
            .find(|row| text(row, "id") == gid)
            .map(|row| text(&row, "name"))
            .context("目标练习组已不存在")?
    } else {
        sanitize_episode_name(show_title)
    };
    let staging = TempDir(
        lib.root
            .join("media")
            .join(format!(".podcast-import-{}", crate::data::id())),
    );
    fs::create_dir_all(&staging.0)?;

    let mut response = client
        .get(&episode.audio_url)
        .send()
        .context("下载播客音频失败，请检查网络或代理设置")?;
    ensure!(
        response.status().is_success(),
        "播客音频返回错误状态：{}",
        response.status()
    );
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    ensure!(
        !content_type.to_ascii_lowercase().starts_with("text/html"),
        "音频链接返回了网页而非音频文件"
    );

    let ext = audio_extension_for(&episode.audio_url, &content_type, &episode.audio_mime);
    let staged_audio = staging.0.join(format!("episode.{ext}"));
    let mut file = fs::File::create(&staged_audio)?;
    let mut buf = [0u8; 32 * 1024];
    let mut total = 0usize;
    let mut first_chunk = Vec::new();
    loop {
        check_cancel(cancel)?;
        let n = response.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n;
        ensure!(total <= MAX_AUDIO_BYTES, "单集音频超过 200 MB 上限");
        if first_chunk.len() < 64 {
            let need = (64 - first_chunk.len()).min(n);
            first_chunk.extend_from_slice(&buf[..need]);
        }
        file.write_all(&buf[..n])?;
    }
    file.flush()?;
    drop(file);
    ensure!(total > 0, "下载的音频文件为空");
    let head = String::from_utf8_lossy(&first_chunk)
        .trim_start()
        .to_ascii_lowercase();
    ensure!(
        !head.starts_with("<!doctype") && !head.starts_with("<html"),
        "音频链接返回了网页内容而非音频文件"
    );

    // Best-effort download of Podcasting 2.0 transcript (.srt / .vtt); never fail the audio import.
    let mut subtitle_imported = false;
    let mut subtitle_note = None;
    if let (Some(tr_url), Some(tr_ext)) = (&episode.transcript_url, &episode.transcript_ext) {
        let tr_result = (|| -> Result<String> {
            let tr_resp = client.get(tr_url).send()?;
            ensure!(
                tr_resp.status().is_success(),
                "字幕状态 {}",
                tr_resp.status()
            );
            let bytes = read_bounded(tr_resp, MAX_TRANSCRIPT_BYTES, cancel)?;
            let body = String::from_utf8(bytes).context("官方字幕不是 UTF-8 文本")?;
            let cues = subtitles::parse(&body);
            ensure!(!cues.is_empty(), "官方字幕中没有可解析的时间轴句子");
            Ok(if tr_ext == "srt" {
                body
            } else {
                subtitles::srt(&cues)
            })
        })();
        match tr_result {
            Ok(srt_body) => {
                let staged_srt = staged_audio.with_extension("srt");
                if fs::write(&staged_srt, srt_body).is_ok() {
                    subtitle_imported = true;
                }
            }
            Err(_) => {
                subtitle_note = Some("官方字幕暂不可用，可在学习页生成字幕".to_string());
            }
        }
    }

    check_cancel(cancel)?;
    let record = lib.import_audio_resolving(&staged_audio, |tx| {
        check_cancel(cancel)?;
        let group_id = if let Some(gid) = target_group_id {
            ensure!(
                tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM listening_practices WHERE id=?)",
                    [gid],
                    |row| row.get::<_, bool>(0)
                )?,
                "目标练习组已不存在"
            );
            gid.to_owned()
        } else {
            Library::practice_in(tx, &group_name)?
        };
        let name = unique_audio_name(tx, &group_id, &episode.title)?;
        check_cancel(cancel)?;
        Ok((group_id, name))
    })?;
    Ok(ImportedEpisode {
        group_id: record.practice_id,
        group_name,
        audio_id: record.id,
        audio_name: record.name,
        audio_url: episode.audio_url.clone(),
        subtitle_imported,
        subtitle_note,
    })
}

/// Best-effort detection of the configured HTTP proxy (environment variable or
/// macOS System Proxy) so `libmpv` streaming preview can reach overseas hosts.
pub fn system_http_proxy() -> Option<String> {
    for key in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(output) = std::process::Command::new("scutil").arg("--proxy").output()
            && output.status.success()
        {
            let text = String::from_utf8_lossy(&output.stdout);
            let mut http_on = false;
            let mut https_on = false;
            let mut http_host = String::new();
            let mut http_port = String::new();
            let mut https_host = String::new();
            let mut https_port = String::new();
            for line in text.lines() {
                let Some((k, v)) = line.split_once(':') else {
                    continue;
                };
                let key = k.trim();
                let val = v.trim();
                match key {
                    "HTTPEnable" => http_on = val == "1",
                    "HTTPSEnable" => https_on = val == "1",
                    "HTTPProxy" => http_host = val.to_string(),
                    "HTTPPort" => http_port = val.to_string(),
                    "HTTPSProxy" => https_host = val.to_string(),
                    "HTTPSPort" => https_port = val.to_string(),
                    _ => {}
                }
            }
            if https_on && !https_host.is_empty() && !https_port.is_empty() {
                return Some(format!("http://{https_host}:{https_port}"));
            }
            if http_on && !http_host.is_empty() && !http_port.is_empty() {
                return Some(format!("http://{http_host}:{http_port}"));
            }
        }
    }
    None
}

fn build_public_audio_client(timeout_secs: u64) -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(timeout_secs))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 6 {
                attempt.error("重定向次数过多")
            } else if let Err(error) = web_doc::validate_web_url(attempt.url().as_str()) {
                attempt.error(error)
            } else {
                attempt.follow()
            }
        }))
        .dns_resolver(std::sync::Arc::new(PublicPodcastResolver))
        .build()?)
}

fn fetch_preview_with_client(
    lib: &Library,
    client: &reqwest::blocking::Client,
    audio_url: &str,
    audio_mime: &str,
    cancel: &Cancel,
) -> Result<PathBuf> {
    check_cancel(cancel)?;
    let mut response = client
        .get(audio_url)
        .send()
        .context("缓冲试听音频失败，请检查网络或系统代理")?;
    ensure!(
        response.status().is_success(),
        "播客音频源返回错误状态：{}",
        response.status()
    );
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    ensure!(
        !content_type.to_ascii_lowercase().starts_with("text/html"),
        "音频链接返回了网页而非音频文件"
    );
    let ext = audio_extension_for(audio_url, &content_type, audio_mime);
    let cache_dir = lib.root.join("cache");
    fs::create_dir_all(&cache_dir)?;
    let target = cache_dir.join(format!("podcast-preview.{ext}"));
    let tmp = cache_dir.join(format!(".podcast-preview-{}.{ext}", crate::data::id()));
    let result = (|| -> Result<PathBuf> {
        let mut file = fs::File::create(&tmp)?;
        let mut buf = [0u8; 32 * 1024];
        let mut total = 0usize;
        let mut first_chunk = Vec::new();
        while total < PREVIEW_CLIP_BYTES {
            check_cancel(cancel)?;
            let want = (PREVIEW_CLIP_BYTES - total).min(buf.len());
            let n = response.read(&mut buf[..want])?;
            if n == 0 {
                break;
            }
            if first_chunk.len() < 64 {
                let need = (64 - first_chunk.len()).min(n);
                first_chunk.extend_from_slice(&buf[..need]);
            }
            file.write_all(&buf[..n])?;
            total += n;
        }
        file.flush()?;
        drop(file);
        ensure!(total > 0, "试听音频内容为空");
        let head = String::from_utf8_lossy(&first_chunk)
            .trim_start()
            .to_ascii_lowercase();
        ensure!(
            !head.starts_with("<!doctype") && !head.starts_with("<html"),
            "音频链接返回了网页内容而非音频文件"
        );
        let _ = fs::remove_file(&target);
        fs::rename(&tmp, &target)?;
        Ok(target)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[derive(Clone, Debug)]
pub struct AudioPreviewStream {
    pub stream_url: String,
    pub http_proxy: Option<String>,
}

fn fetch_transcript_cues_with_client(
    client: &reqwest::blocking::Client,
    transcript_url: &str,
    cancel: &Cancel,
) -> Vec<subtitles::Cue> {
    let result = (|| -> Result<Vec<subtitles::Cue>> {
        check_cancel(cancel)?;
        let resp = client.get(transcript_url).send()?;
        ensure!(resp.status().is_success(), "字幕状态 {}", resp.status());
        let bytes = read_bounded(resp, MAX_TRANSCRIPT_BYTES, cancel)?;
        let body = String::from_utf8(bytes).context("官方字幕不是 UTF-8 文本")?;
        Ok(subtitles::parse(&body))
    })();
    result.unwrap_or_default()
}

fn resolve_preview_stream_with_client(
    client: &reqwest::blocking::Client,
    audio_url: &str,
    cancel: &Cancel,
    http_proxy: Option<String>,
) -> Result<AudioPreviewStream> {
    check_cancel(cancel)?;
    let response = client
        .get(audio_url)
        .header(reqwest::header::RANGE, "bytes=0-63")
        .send()
        .context("连接播客音频流失败，请检查网络或系统代理")?;
    ensure!(
        response.status().is_success(),
        "播客音频源返回错误状态：{}",
        response.status()
    );
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    ensure!(
        !content_type.to_ascii_lowercase().starts_with("text/html"),
        "音频链接返回了网页而非音频文件"
    );
    let final_url = response.url().to_string();
    let mut first_chunk = Vec::with_capacity(64);
    let _ = response.take(64).read_to_end(&mut first_chunk);
    check_cancel(cancel)?;
    let head = String::from_utf8_lossy(&first_chunk)
        .trim_start()
        .to_ascii_lowercase();
    ensure!(
        !head.starts_with("<!doctype") && !head.starts_with("<html"),
        "音频链接返回了网页内容而非音频文件"
    );
    Ok(AudioPreviewStream {
        stream_url: final_url,
        http_proxy,
    })
}

pub fn resolve_preview_stream(audio_url: &str, cancel: &Cancel) -> Result<AudioPreviewStream> {
    check_cancel(cancel)?;
    web_doc::validate_web_url(audio_url)?;
    resolve_preview_stream_with_client(
        &build_public_audio_client(20)?,
        audio_url,
        cancel,
        system_http_proxy(),
    )
}

pub fn fetch_preview_subtitles(url: &str, cancel: &Cancel) -> Vec<subtitles::Cue> {
    if web_doc::validate_web_url(url).is_err() {
        return Vec::new();
    }
    build_public_audio_client(15)
        .map(|client| fetch_transcript_cues_with_client(&client, url, cancel))
        .unwrap_or_default()
}

fn fixture_client(url: &str) -> Result<reqwest::blocking::Client> {
    ensure_loopback_fixture_url(url)?;
    Ok(reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()?)
}

pub fn resolve_preview_stream_local_fixture(
    audio_url: &str,
    cancel: &Cancel,
) -> Result<AudioPreviewStream> {
    resolve_preview_stream_with_client(&fixture_client(audio_url)?, audio_url, cancel, None)
}

pub fn fetch_preview_subtitles_local_fixture(
    url: &str,
    cancel: &Cancel,
) -> Result<Vec<subtitles::Cue>> {
    Ok(fetch_transcript_cues_with_client(
        &fixture_client(url)?,
        url,
        cancel,
    ))
}

/// Download a small (~768 KiB) preview prefix via `reqwest` (respecting system
/// proxy and SSRF rules) into `lib.root/cache/` so `libmpv` can play it locally
/// without failing on proxy-gated overseas podcast hosts.
pub fn fetch_preview_clip(
    lib: &Library,
    audio_url: &str,
    audio_mime: &str,
    cancel: &Cancel,
) -> Result<PathBuf> {
    check_cancel(cancel)?;
    let _ = web_doc::validate_web_url(audio_url)?;
    let client = build_public_audio_client(25)?;
    fetch_preview_with_client(lib, &client, audio_url, audio_mime, cancel)
}

pub fn fetch_preview_clip_local_fixture(
    lib: &Library,
    audio_url: &str,
    audio_mime: &str,
    cancel: &Cancel,
) -> Result<PathBuf> {
    ensure_loopback_fixture_url(audio_url)?;
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()?;
    fetch_preview_with_client(lib, &client, audio_url, audio_mime, cancel)
}

/// Download a public podcast episode (and optional SRT/VTT transcript) and
/// import it into `target_group_id` or a group named after `show_title`.
pub fn import_episode(
    lib: &Library,
    show_title: &str,
    target_group_id: Option<&str>,
    episode: &PodcastEpisode,
    cancel: &Cancel,
) -> Result<ImportedEpisode> {
    check_cancel(cancel)?;
    let _ = web_doc::validate_web_url(&episode.audio_url)?;
    if let Some(tr_url) = &episode.transcript_url {
        let _ = web_doc::validate_web_url(tr_url)?;
    }
    let client = build_public_audio_client(180)?;
    download_episode_with_client(lib, &client, show_title, target_group_id, episode, cancel)
}

struct PublicPodcastResolver;

impl reqwest::dns::Resolve for PublicPodcastResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addrs = tokio::task::spawn_blocking(move || {
                use std::net::ToSocketAddrs;
                (host.as_str(), 0)
                    .to_socket_addrs()
                    .map(|iter| iter.collect::<Vec<_>>())
            })
            .await
            .map_err(|error| -> Box<dyn std::error::Error + Send + Sync> { Box::new(error) })?
            .map_err(|error| -> Box<dyn std::error::Error + Send + Sync> { Box::new(error) })?;
            if addrs.is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "无法解析主机地址",
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            if addrs.iter().any(|addr| !is_public_ip(addr.ip())) {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "拒绝连接本机或内网地址",
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

fn is_public_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            !v4.is_private()
                && !v4.is_loopback()
                && !v4.is_link_local()
                && !v4.is_broadcast()
                && !v4.is_documentation()
                && !v4.is_unspecified()
                && !v4.is_multicast()
                && !(v4.octets()[0] == 100 && (64..=127).contains(&v4.octets()[1]))
        }
        std::net::IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_public_ip(std::net::IpAddr::V4(mapped));
            }
            !v6.is_loopback()
                && !v6.is_unspecified()
                && !v6.is_multicast()
                && !v6.is_unique_local()
                && !v6.is_unicast_link_local()
        }
    }
}

fn ensure_loopback_fixture_url(raw: &str) -> Result<()> {
    let parsed = url::Url::parse(raw).context("本地夹具链接无效")?;
    ensure!(parsed.scheme() == "http", "仅支持本地 http 夹具");
    let loopback = match parsed.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(name)) => name == "localhost",
        None => false,
    };
    ensure!(loopback, "本地夹具仅允许 loopback 地址");
    Ok(())
}

/// Localhost-only test helper so E2E suites can verify real HTTP RSS parsing,
/// episode download, transcript attachment, HTML error rejection, and cancel
/// cleanup without weakening production SSRF protection.
pub fn fetch_feed_local_fixture(feed_url: &str, cancel: &Cancel) -> Result<FeedResult> {
    ensure_loopback_fixture_url(feed_url)?;
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()?;
    fetch_feed_with_client(&client, feed_url, cancel)
}

pub fn import_episode_local_fixture(
    lib: &Library,
    show_title: &str,
    target_group_id: Option<&str>,
    episode: &PodcastEpisode,
    cancel: &Cancel,
) -> Result<ImportedEpisode> {
    ensure_loopback_fixture_url(&episode.audio_url)?;
    if let Some(tr) = &episode.transcript_url {
        ensure_loopback_fixture_url(tr)?;
    }
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()?;
    download_episode_with_client(lib, &client, show_title, target_group_id, episode, cancel)
}
