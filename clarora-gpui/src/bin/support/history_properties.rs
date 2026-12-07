//! Deterministic property coverage for invariants fixed in historical GPUI
//! and desktop-packaging commits. Each family generates a reproducible set of
//! combinations from a fixed seed (or an exhaustive bound) and exercises the
//! same public production entry points the application uses.
use super::*;
use chrono::TimeZone;
use clarora_gpui::{
    backup::local_commit::{self, FileChange, Kind},
    data::{self, Library},
    focus_periods,
    language::TargetLang,
    process, subtitles, video_progress, video_source,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::SystemTime,
};

/// Fixed seed so a failure is reproducible from the report alone.
const SEED: u64 = 0x5EED_1234_ABCD_0001;

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }

    fn range(&mut self, low: u64, high: u64) -> u64 {
        low + self.below(high - low + 1)
    }
}

struct ValidLink {
    input: &'static str,
    canonical: &'static str,
    source: Option<process::VideoSource>,
    /// False for short links that are not yet resolved into an origin URL.
    origin: bool,
    /// False for bare IDs, where a surrounding share text is not accepted.
    url: bool,
}

fn link_cases() -> Vec<ValidLink> {
    use process::VideoSource::*;
    vec![
        ValidLink {
            input: "https://www.youtube.com/watch?v=jNQXAC9IVRw",
            canonical: "https://www.youtube.com/watch?v=jNQXAC9IVRw",
            source: Some(YouTube),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://youtu.be/jNQXAC9IVRw?t=42",
            canonical: "https://www.youtube.com/watch?v=jNQXAC9IVRw",
            source: Some(YouTube),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://www.youtube.com/shorts/jNQXAC9IVRw",
            canonical: "https://www.youtube.com/watch?v=jNQXAC9IVRw",
            source: Some(YouTube),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://music.youtube.com/watch?v=jNQXAC9IVRw&list=RDfixture",
            canonical: "https://www.youtube.com/watch?v=jNQXAC9IVRw",
            source: Some(YouTube),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://www.youtube.com/embed/jNQXAC9IVRw",
            canonical: "https://www.youtube.com/watch?v=jNQXAC9IVRw",
            source: Some(YouTube),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "BV1xx411c7mD",
            canonical: "https://www.bilibili.com/video/BV1xx411c7mD",
            source: None,
            origin: true,
            url: false,
        },
        ValidLink {
            input: "av12345",
            canonical: "https://www.bilibili.com/video/av12345",
            source: None,
            origin: true,
            url: false,
        },
        ValidLink {
            input: "https://m.bilibili.com/video/BV1xx411c7mD/?p=2&spm_id_from=333",
            canonical: "https://www.bilibili.com/video/BV1xx411c7mD?p=2",
            source: None,
            origin: true,
            url: true,
        },
        ValidLink {
            input: "7607104129969849061",
            canonical: "https://www.douyin.com/video/7607104129969849061",
            source: Some(Douyin),
            origin: true,
            url: false,
        },
        ValidLink {
            input: "https://www.douyin.com/video/7607104129969849061?previous_page=search",
            canonical: "https://www.douyin.com/video/7607104129969849061",
            source: Some(Douyin),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://m.douyin.com/share/video/7607104129969849061",
            canonical: "https://www.douyin.com/video/7607104129969849061",
            source: Some(Douyin),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://v.douyin.com/abcDEF_12/",
            canonical: "https://v.douyin.com/abcDEF_12/",
            source: Some(Douyin),
            origin: false,
            url: true,
        },
        ValidLink {
            input: "https://www.tiktok.com/@tester/video/7607104129969849062",
            canonical: "https://www.tiktok.com/@tester/video/7607104129969849062",
            source: Some(TikTok),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://www.tiktok.com/@creator/video/7607104129969849062?lang=en",
            canonical: "https://www.tiktok.com/@creator/video/7607104129969849062",
            source: Some(TikTok),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://www.tiktok.com/t/7607104129969849062/",
            canonical: "https://www.tiktok.com/@_/video/7607104129969849062",
            source: Some(TikTok),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://vt.tiktok.com/ZMfixture/",
            canonical: "https://vt.tiktok.com/ZMfixture/",
            source: Some(TikTok),
            origin: false,
            url: true,
        },
        ValidLink {
            input: "https://www.facebook.com/watch/?v=1234567890&ref=share",
            canonical: "https://www.facebook.com/watch/?v=1234567890",
            source: Some(Facebook),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://web.facebook.com/reel/1234567890/",
            canonical: "https://www.facebook.com/watch/?v=1234567890",
            source: Some(Facebook),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://www.facebook.com/videos/1234567890/",
            canonical: "https://www.facebook.com/watch/?v=1234567890",
            source: Some(Facebook),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://www.facebook.com/share/v/AbCd_12-3/",
            canonical: "https://www.facebook.com/share/v/AbCd_12-3/",
            source: Some(Facebook),
            origin: false,
            url: true,
        },
        ValidLink {
            input: "https://fb.watch/abc123/",
            canonical: "https://fb.watch/abc123/",
            source: Some(Facebook),
            origin: false,
            url: true,
        },
        ValidLink {
            input: "https://www.instagram.com/reel/AbC-1_2/",
            canonical: "https://www.instagram.com/p/AbC-1_2/",
            source: Some(Instagram),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://instagram.com/creator/p/AbC-1_2/?utm=1",
            canonical: "https://www.instagram.com/p/AbC-1_2/",
            source: Some(Instagram),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://www.instagram.com/p/AbC-1_2/",
            canonical: "https://www.instagram.com/p/AbC-1_2/",
            source: Some(Instagram),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://weibo.com/tv/show/1034:4567890123456789",
            canonical: "https://weibo.com/tv/show/1034:4567890123456789",
            source: Some(Weibo),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://weibo.com/tv/show/1034%3A4567890123456789",
            canonical: "https://weibo.com/tv/show/1034:4567890123456789",
            source: Some(Weibo),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://m.weibo.cn/status/4567890123456789",
            canonical: "https://weibo.com/0/4567890123456789",
            source: Some(Weibo),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://weibo.com/1234567890/AbC123?refer_flag=1",
            canonical: "https://weibo.com/0/AbC123",
            source: Some(Weibo),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://video.weibo.com/show?fid=1034:4567890123456789&x=1",
            canonical: "https://weibo.com/tv/show/1034:4567890123456789",
            source: Some(Weibo),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://t.cn/abc123",
            canonical: "https://t.cn/abc123",
            source: Some(Weibo),
            origin: false,
            url: true,
        },
        ValidLink {
            input: "https://x.com/creator/status/1234567890123456789?s=20",
            canonical: "https://x.com/i/web/status/1234567890123456789",
            source: Some(X),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://twitter.com/creator/status/1234567890123456789/video/2",
            canonical: "https://x.com/i/web/status/1234567890123456789/video/2",
            source: Some(X),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://mobile.x.com/statuses/1234567890123456789",
            canonical: "https://x.com/i/web/status/1234567890123456789",
            source: Some(X),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://x.com/i/videos/tweet/1234567890123456789",
            canonical: "https://x.com/i/web/status/1234567890123456789",
            source: Some(X),
            origin: true,
            url: true,
        },
        ValidLink {
            input: "https://t.co/abc123",
            canonical: "https://t.co/abc123",
            source: Some(X),
            origin: false,
            url: true,
        },
    ]
}

fn invalid_links() -> &'static [&'static str] {
    &[
        "",
        "no link in this sentence",
        "http://www.youtube.com/watch?v=jNQXAC9IVRw",
        "https://www.youtube.com.evil.test/watch?v=jNQXAC9IVRw",
        "https://www.youtube.com/watch?v=short",
        "https://www.youtube.com/playlist?list=PLfixture",
        "https://user:pass@www.youtube.com/watch?v=jNQXAC9IVRw",
        "https://www.youtube.com:8443/watch?v=jNQXAC9IVRw",
        "https://www.bilibili.com.evil.test/video/BV1xx411c7mD",
        "https://www.bilibili.com/video/BV1xx411c7mD?p=0",
        "https://www.bilibili.com/video/BV1xx411c7mD?p=2&p=3",
        "https://www.bilibili.com/video/BV123",
        "https://www.douyin.com/note/7607104129969849061",
        "https://www.douyin.com/video/1234",
        "https://v.douyin.com/bad/code/",
        "https://www.tiktok.com/@creator/video/123",
        "https://www.tiktok.com/@creator/photo/7607104129969849062",
        "https://www.facebook.com/watch/?v=0",
        "https://www.facebook.com/login/?next=/watch",
        "https://www.instagram.com/accounts/p/AbC-1_2/",
        "https://www.instagram.com/reel/",
        "https://x.com/creator/status/not-a-number",
        "https://x.com/creator/status/1234567890123456789/video/0",
        "https://weibo.com/tv/show/0:4567890123456789",
        "https://t.cn/bad/code",
        "https://example.invalid/watch?v=jNQXAC9IVRw",
    ]
}

fn add_tracker(input: &str, tracker: &str) -> String {
    if tracker.is_empty() {
        return input.to_owned();
    }
    if input.contains('#') || tracker.starts_with('#') {
        return format!("{input}{tracker}");
    }
    let separator = if input.contains('?') { '&' } else { '?' };
    format!("{input}{separator}{tracker}")
}

fn assert_link(input: &str, expected: &str, source: Option<process::VideoSource>) -> Result<()> {
    match process::normalize_video_link(input) {
        Ok(process::VideoLink::Bilibili(url)) => {
            ensure!(
                source.is_none() && url == expected,
                "bilibili link mismatch: input={input:?} got={url} want={expected}"
            );
        }
        Ok(process::VideoLink::External(actual, url)) => {
            ensure!(
                source == Some(actual) && url == expected,
                "external link mismatch: input={input:?} got={actual:?} {url} want={source:?} {expected}"
            );
        }
        Err(error) => anyhow::bail!("rejected valid link {input:?}: {error:#}"),
    }
    // Normalization is idempotent; a second import must not drift.
    assert_link_once(expected, expected, source)?;
    Ok(())
}

fn assert_link_once(
    input: &str,
    expected: &str,
    source: Option<process::VideoSource>,
) -> Result<()> {
    match process::normalize_video_link(input) {
        Ok(process::VideoLink::Bilibili(url)) => ensure!(
            source.is_none() && url == expected,
            "non-idempotent bilibili normalization: {input:?} -> {url}"
        ),
        Ok(process::VideoLink::External(actual, url)) => ensure!(
            source == Some(actual) && url == expected,
            "non-idempotent external normalization: {input:?} -> {actual:?} {url}"
        ),
        Err(error) => anyhow::bail!("canonical link {input:?} was rejected: {error:#}"),
    }
    Ok(())
}

fn link_properties(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let mut rng = Lcg(SEED ^ 0x11);
    let prefixes = ["", "看这个 ", "分享：", "【链接】"];
    let suffixes = ["", " 很好看", "。推荐", "）推荐"];
    let trackers = ["", "utm_source=history", "feature=share"];
    let mut checked = 0usize;
    let mut cases = vec![];
    for case in link_cases() {
        if case.url {
            for prefix in prefixes {
                for suffix in suffixes {
                    for tracker in trackers {
                        let input = format!("{prefix}{}{suffix}", add_tracker(case.input, tracker));
                        assert_link(&input, case.canonical, case.source)?;
                        if case.origin {
                            let origin = video_source::Origin::parse_url(&input)?;
                            origin.validate()?;
                            let canonical = video_source::Origin::parse_url(case.canonical)?;
                            ensure!(
                                origin.source_key() == canonical.source_key()
                                    && origin.platform == canonical.platform
                                    && origin.id == canonical.id
                                    && origin.part == canonical.part,
                                "unstable origin identity for {input:?}"
                            );
                            checked += 1;
                        }
                    }
                }
            }
        } else {
            for input in [
                case.input.to_owned(),
                format!("  {}  ", case.input),
                format!("\t{}\n", case.input),
            ] {
                assert_link(&input, case.canonical, case.source)?;
                if case.origin {
                    let origin = video_source::Origin::parse_url(&input)?;
                    origin.validate()?;
                    let canonical = video_source::Origin::parse_url(case.canonical)?;
                    ensure!(
                        origin.source_key() == canonical.source_key(),
                        "unstable bare-ID origin identity for {input:?}"
                    );
                    checked += 1;
                }
            }
        }
    }
    // Query order, host case and fragment do not change identity.
    let ordered = [
        "https://www.youtube.com/watch?list=RDfixture&v=jNQXAC9IVRw&t=30",
        "https://WWW.YouTube.com/watch?v=jNQXAC9IVRw#comments",
        "https://youtu.be/jNQXAC9IVRw?si=history",
        "https://www.facebook.com/watch?ref=x&v=1234567890",
        "https://www.instagram.com/creator/reels/AbC-1_2/",
    ];
    let expected = [
        "https://www.youtube.com/watch?v=jNQXAC9IVRw",
        "https://www.youtube.com/watch?v=jNQXAC9IVRw",
        "https://www.youtube.com/watch?v=jNQXAC9IVRw",
        "https://www.facebook.com/watch/?v=1234567890",
        "https://www.instagram.com/p/AbC-1_2/",
    ];
    for (input, canonical) in ordered.into_iter().zip(expected) {
        assert_link(
            input,
            canonical,
            None.or_else(|| {
                if canonical.contains("youtube") {
                    Some(process::VideoSource::YouTube)
                } else if canonical.contains("facebook") {
                    Some(process::VideoSource::Facebook)
                } else if canonical.contains("instagram") {
                    Some(process::VideoSource::Instagram)
                } else {
                    None
                }
            }),
        )?;
        checked += 1;
    }
    // Bare numeric IDs are Douyin; TikTok must be distinguished by its URL.
    match process::normalize_video_link("7607104129969849062")? {
        process::VideoLink::External(process::VideoSource::Douyin, url)
            if url == "https://www.douyin.com/video/7607104129969849062" => {}
        _ => anyhow::bail!("bare numeric ID did not resolve to Douyin"),
    }
    match process::normalize_video_link("https://www.tiktok.com/@tester/video/7607104129969849062")?
    {
        process::VideoLink::External(process::VideoSource::TikTok, url)
            if url == "https://www.tiktok.com/@tester/video/7607104129969849062" => {}
        _ => anyhow::bail!("TikTok URL did not resolve to TikTok"),
    }
    ensure!(
        video_source::Origin::parse_url("7607104129969849062")?.platform
            == video_source::Platform::Douyin,
        "bare numeric ID origin platform is not Douyin"
    );
    checked += 2;
    for input in invalid_links() {
        ensure!(
            process::normalize_video_link(input).is_err(),
            "invalid link was accepted: {input:?}"
        );
        ensure!(
            video_source::Origin::parse_url(input).is_err(),
            "invalid link produced an origin: {input:?}"
        );
    }
    // Tampered origins never validate against their own canonical URL.
    let origin = video_source::Origin::parse_url("https://www.youtube.com/watch?v=jNQXAC9IVRw")?;
    let mut tampered_url = origin.clone();
    tampered_url.url = "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into();
    ensure!(
        tampered_url.validate().is_err(),
        "tampered URL identity validated"
    );
    let mut tampered_id = origin.clone();
    tampered_id.id = "bad\nid".into();
    ensure!(
        tampered_id.validate().is_err(),
        "control character ID validated"
    );
    let mut tampered_part = origin.clone();
    tampered_part.part = Some("2".into());
    ensure!(tampered_part.validate().is_err(), "tampered part validated");
    // Deterministic generated whitespace/tracker noise stays within the same
    // family: replay a random subset against the canonical table.
    for _ in 0..120 {
        let case = &link_cases()[rng.below(link_cases().len() as u64) as usize];
        let mut input = case.input.to_owned();
        if case.url {
            input = add_tracker(
                &input,
                trackers[1 + rng.below(trackers.len() as u64 - 1) as usize],
            );
            input = format!(
                "{}{input}{}",
                prefixes[rng.below(prefixes.len() as u64) as usize],
                suffixes[rng.below(suffixes.len() as u64) as usize]
            );
        } else {
            input = format!("{}{input}{}", prefixes[0], suffixes[0]);
        }
        assert_link(&input, case.canonical, case.source)?;
        checked += 1;
    }
    cases.push(json!({"case":"link forms and origin identity","combinations":checked,"seed":SEED}));
    let evidence = root.join("history-link-properties.json");
    fs::write(&evidence, serde_json::to_vec_pretty(&cases)?)?;
    results.push(json!({
        "workflow": "视频链接变体 → 规范化幂等 → 跨平台稳定来源键 → 伪造来源拒绝",
        "passed": true,
        "combinations": checked,
        "evidence": "history-link-properties.json"
    }));
    Ok(())
}

fn item(position: f64, completed: bool, updated_ms: u64) -> video_progress::Item {
    video_progress::Item {
        position,
        completed,
        sentence_repeat: None,
        repeat_mode: updated_ms as usize % 3,
        reading: video_progress::Reading::default(),
        updated_ms,
    }
}

fn state_json(
    items: &BTreeMap<String, video_progress::Item>,
    parts: &BTreeMap<String, video_progress::PartsAnchor>,
    recent: Option<&str>,
) -> Value {
    let items = items
        .iter()
        .map(|(key, item)| (key.clone(), serde_json::to_value(item).expect("item JSON")))
        .collect::<serde_json::Map<_, _>>();
    let parts = parts
        .iter()
        .map(|(key, anchor)| {
            (
                key.clone(),
                serde_json::to_value(anchor).expect("anchor JSON"),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    json!({
        "version": 1,
        "recent": recent,
        "items": items,
        "parts": parts,
    })
}

fn json_map(value: &Value, key: &str) -> BTreeMap<String, Value> {
    value
        .get(key)
        .and_then(Value::as_object)
        .map(|map| map.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default()
}

fn progress_properties(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let mut rng = Lcg(SEED ^ 0x22);
    let mut checked = 0usize;
    for round in 0..80u64 {
        let mut left_items = BTreeMap::new();
        let mut right_items = BTreeMap::new();
        let mut left_parts = BTreeMap::new();
        let mut right_parts = BTreeMap::new();
        for index in 0..4u64 {
            let key = format!("f:/fixture/{round}/left-{index}");
            left_items.insert(
                key.clone(),
                item(
                    rng.range(0, 900) as f64 / 10.,
                    rng.below(4) == 0,
                    rng.range(1, 1_000_000),
                ),
            );
            if index < 2 {
                left_parts.insert(
                    key,
                    video_progress::PartsAnchor {
                        index: rng.below(20) as usize,
                        offset: rng.below(99) as f32 / 100.,
                    },
                );
            }
        }
        for index in 0..4u64 {
            let shared = if index < 2 {
                format!("f:/fixture/{round}/left-{index}")
            } else {
                format!("f:/fixture/{round}/right-{index}")
            };
            right_items.insert(
                shared.clone(),
                item(
                    rng.range(0, 900) as f64 / 10.,
                    rng.below(4) == 0,
                    1_000_000 + rng.range(1, 1_000_000),
                ),
            );
            if index == 2 {
                right_parts.insert(
                    shared,
                    video_progress::PartsAnchor {
                        index: rng.range(0, 20) as usize,
                        offset: rng.range(0, 99) as f32 / 100.,
                    },
                );
            }
        }
        let left_recent = format!("f:/fixture/{round}/left-1");
        let right_recent = format!("f:/fixture/{round}/right-3");
        let left =
            serde_json::to_string(&state_json(&left_items, &left_parts, Some(&left_recent)))?;
        let right =
            serde_json::to_string(&state_json(&right_items, &right_parts, Some(&right_recent)))?;
        let merged = video_progress::Progress::merge_saved(&left, &right)
            .context("merge_saved rejected supported states")?;
        ensure!(
            video_progress::Progress::is_valid_saved(&merged),
            "merge produced an unreadable state"
        );
        // Idempotent for the same incoming map.
        let idempotent = video_progress::Progress::merge_saved(&merged, &right)
            .context("idempotent merge rejected supported states")?;
        ensure!(
            serde_json::from_str::<Value>(&idempotent)? == serde_json::from_str::<Value>(&merged)?,
            "merge is not idempotent"
        );
        // Order-independent for distinct keys and identical for shared keys
        // because updated_ms decides, not the merge order.
        let reverse = video_progress::Progress::merge_saved(&right, &left)
            .context("reverse merge rejected supported states")?;
        let merged_value: Value = serde_json::from_str(&merged)?;
        let reverse_value: Value = serde_json::from_str(&reverse)?;
        ensure!(
            json_map(&merged_value, "items") == json_map(&reverse_value, "items")
                && json_map(&merged_value, "parts") == json_map(&reverse_value, "parts"),
            "merge order changed a supported item or parts anchor"
        );
        let mut expected_items = left_items.clone();
        for (key, incoming) in &right_items {
            let replace = expected_items
                .get(key)
                .is_none_or(|local| incoming.updated_ms > local.updated_ms);
            if replace {
                expected_items.insert(key.clone(), incoming.clone());
            }
        }
        let expected = json_map(
            &state_json(&expected_items, &left_parts, Some(&left_recent)),
            "items",
        );
        ensure!(
            json_map(&merged_value, "items") == expected,
            "newest updated_ms did not win for round {round}"
        );
        let mut expected_parts = right_parts.clone();
        expected_parts.extend(left_parts.clone());
        let merged_parts: BTreeMap<String, video_progress::PartsAnchor> =
            serde_json::from_value(merged_value["parts"].clone())?;
        ensure!(
            merged_parts == expected_parts,
            "parts merge did not prefer the existing anchor: {merged_parts:?} != {expected_parts:?}"
        );
        ensure!(
            merged_value["recent"] == json!(left_recent),
            "existing recent key was not retained"
        );
        checked += 1;
    }
    // A real colliding parts key proves existing-wins (and therefore
    // non-commutativity when the same key carries a different anchor).
    let collision = "parts:collision".to_owned();
    let mut left_parts = BTreeMap::new();
    left_parts.insert(
        collision.clone(),
        video_progress::PartsAnchor {
            index: 1,
            offset: 0.2,
        },
    );
    let mut right_parts = BTreeMap::new();
    right_parts.insert(
        collision.clone(),
        video_progress::PartsAnchor {
            index: 9,
            offset: 0.8,
        },
    );
    let left = serde_json::to_string(&state_json(&BTreeMap::new(), &left_parts, None))?;
    let right = serde_json::to_string(&state_json(&BTreeMap::new(), &right_parts, None))?;
    let forward: Value = serde_json::from_str(
        &video_progress::Progress::merge_saved(&left, &right).context("parts merge")?,
    )?;
    let backward: Value = serde_json::from_str(
        &video_progress::Progress::merge_saved(&right, &left).context("parts reverse merge")?,
    )?;
    let forward_parts: BTreeMap<String, video_progress::PartsAnchor> =
        serde_json::from_value(forward["parts"].clone())?;
    let backward_parts: BTreeMap<String, video_progress::PartsAnchor> =
        serde_json::from_value(backward["parts"].clone())?;
    let left_anchor = left_parts
        .get(collision.as_str())
        .cloned()
        .context("left anchor")?;
    let right_anchor = right_parts
        .get(collision.as_str())
        .cloned()
        .context("right anchor")?;
    ensure!(
        forward_parts.get(collision.as_str()) == Some(&left_anchor)
            && backward_parts.get(collision.as_str()) == Some(&right_anchor)
            && left_anchor != right_anchor,
        "colliding parts keys did not keep the existing anchor: {forward_parts:?} / {backward_parts:?}"
    );
    // Equal timestamps keep the existing item, so the merge order is visible.
    let equal_key = "f:/fixture/equal".to_owned();
    let mut equal_left = BTreeMap::new();
    equal_left.insert(equal_key.clone(), item(10., false, 42));
    let mut equal_right = BTreeMap::new();
    equal_right.insert(equal_key.clone(), item(90., false, 42));
    let equal_left = serde_json::to_string(&state_json(&equal_left, &BTreeMap::new(), None))?;
    let equal_right = serde_json::to_string(&state_json(&equal_right, &BTreeMap::new(), None))?;
    let forward: Value = serde_json::from_str(
        &video_progress::Progress::merge_saved(&equal_left, &equal_right).context("equal merge")?,
    )?;
    let backward: Value = serde_json::from_str(
        &video_progress::Progress::merge_saved(&equal_right, &equal_left)
            .context("equal reverse merge")?,
    )?;
    ensure!(
        forward["items"]
            .get(equal_key.as_str())
            .and_then(|value| value.get("position"))
            == Some(&json!(10.))
            && backward["items"]
                .get(equal_key.as_str())
                .and_then(|value| value.get("position"))
                == Some(&json!(90.)),
        "equal timestamps did not keep the existing item"
    );
    // Malformed entries are dropped without discarding readable ones.
    let mut base_items = BTreeMap::new();
    base_items.insert("/good".to_owned(), item(10., false, 10));
    let mut malformed = state_json(&base_items, &BTreeMap::new(), None);
    malformed["items"]["/bad"] = json!({"position": -1.0, "updated_ms": 20});
    malformed["items"][""] = json!({"position": 5.0, "updated_ms": 30});
    let salvaged = video_progress::Progress::merge_saved(&malformed.to_string(), "")
        .context("salvage rejected a readable map")?;
    ensure!(
        video_progress::Progress::is_valid_saved(&salvaged)
            && json_map(&serde_json::from_str(&salvaged)?, "items").len() == 1,
        "malformed progress entries were retained"
    );
    // A future format must never be rewritten as v1.
    ensure!(
        video_progress::Progress::merge_saved(r#"{"version":2,"items":{}}"#, "").is_none()
            && video_progress::Progress::merge_saved("", "").is_none(),
        "unsupported or empty progress state was rewritten"
    );
    // Resume boundaries are inclusive on the safe side.
    ensure!(
        matches!(video_progress::resume(None), video_progress::Resume::None)
            && matches!(
                video_progress::resume(Some(&item(0.5, false, 1))),
                video_progress::Resume::None
            )
            && matches!(
                video_progress::resume(Some(&item(0.5001, false, 1))),
                video_progress::Resume::Continue
            )
            && matches!(
                video_progress::resume(Some(&item(1., true, 1))),
                video_progress::Resume::Replay
            ),
        "resume threshold regression"
    );
    // Path remap keeps the newest item and moves the recent pointer.
    let remap_root = root.join("history-progress-remap");
    let lib = Library::open(remap_root.clone())?;
    let old = remap_root.join("old.mp4");
    let new = remap_root.join("new.mp4");
    fs::write(&old, b"old")?;
    fs::write(&new, b"new")?;
    let old_key = format!("f:{}", old.canonicalize()?.to_string_lossy());
    let new_key = format!("f:{}", new.canonicalize()?.to_string_lossy());
    for (old_time, new_time, expected_position) in
        [(200, 100, 44.), (100, 200, 12.), (100, 100, 44.)]
    {
        let remap_items = BTreeMap::from([
            (old_key.clone(), item(44., false, old_time)),
            (new_key.clone(), item(12., false, new_time)),
        ]);
        lib.set_setting(
            video_progress::KEY,
            &serde_json::to_string(&state_json(&remap_items, &BTreeMap::new(), Some(&old_key)))?,
        )?;
        let mut progress = video_progress::Progress::load(&lib);
        ensure!(
            progress.remap_path(&old, &new),
            "path remap did not move progress"
        );
        progress.save(&lib)?;
        let reopened = video_progress::Progress::load(&Library::open(remap_root.clone())?);
        ensure!(
            reopened
                .get(&new_key)
                .is_some_and(|value| value.position == expected_position),
            "path remap did not persist the expected position: source={old_time}, target={new_time}"
        );
        let saved: Value = serde_json::from_str(&lib.setting(video_progress::KEY)?)?;
        ensure!(
            saved["recent"] == json!(new_key) && saved["items"].get(old_key.as_str()).is_none(),
            "path remap did not move the recent pointer or remove the old key: source={old_time}, target={new_time}"
        );
        let mut removed = video_progress::Progress::load(&lib);
        ensure!(
            !removed.remap_path(&old, &new),
            "remapping a removed source reported success"
        );
        removed.save(&lib)?;
        let after_retry: Value = serde_json::from_str(&lib.setting(video_progress::KEY)?)?;
        ensure!(
            after_retry == saved,
            "remapping a removed source changed the saved state"
        );
    }
    let evidence = root.join("history-progress-properties.json");
    fs::write(
        &evidence,
        serde_json::to_vec_pretty(&json!({"rounds":checked,"seed":SEED}))?,
    )?;
    results.push(json!({
        "workflow": "视频进度合并：较新时间戳优先、幂等、顺序无关、坏条目隔离、路径重映射持久化",
        "passed": true,
        "rounds": checked,
        "evidence": "history-progress-properties.json"
    }));
    Ok(())
}

fn local_ms(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
) -> Option<chrono::DateTime<chrono::Local>> {
    use chrono::TimeZone;
    chrono::Local
        .with_ymd_and_hms(year, month, day, hour, minute, 0)
        .single()
}

fn study_day_properties(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let mut checked = 0usize;
    // Exhaustive minute-of-day bound around the 04:00 local boundary.
    for (year, month, day) in [(2026, 1, 2), (2026, 6, 15), (2026, 11, 17)] {
        for hour in 0..24 {
            for minute in [0, 1, 30, 59] {
                let Some(time) = local_ms(year, month, day, hour, minute) else {
                    // A local time skipped by a clock change does not exist.
                    continue;
                };
                let date = time.date_naive();
                let expected = if hour < 4 {
                    date.pred_opt().unwrap_or(date)
                } else {
                    date
                }
                .format("%Y-%m-%d")
                .to_string();
                ensure!(
                    data::study_day(time) == expected
                        && focus_periods::study_day_of(time.timestamp_millis() as u64).as_deref()
                            == Some(expected.as_str()),
                    "study day boundary disagrees at {time}"
                );
                checked += 1;
            }
        }
    }
    // Day bounds and clipping partition closed segments exactly.
    let day = "2026-11-17";
    let (start, end) = focus_periods::day_bounds(day).context("study day bounds")?;
    ensure!(end > start, "day bounds are inverted");
    let mut rng = Lcg(SEED ^ 0x33);
    let mut clipped = 0usize;
    for index in 0..160u64 {
        let offset = rng.range(0, (end - start) + 4 * 3_600_000);
        let started = start.saturating_sub(3_600_000) + offset;
        let duration = rng.range(1, 240) * 60_000;
        let ended = started + duration;
        let kind = if index % 2 == 0 {
            focus_periods::FOCUS
        } else {
            focus_periods::PAUSE
        };
        let segment = focus_periods::Segment {
            id: format!("fixture-{index}"),
            round_id: "history-property-round".into(),
            kind: kind.into(),
            started_ms: started,
            ended_ms: Some(ended),
            checkpoint_ms: ended,
        };
        let expected_start = started.max(start);
        let expected_end = ended.min(end);
        let should_clip = started < end && ended > start && expected_end > expected_start;
        let clip = focus_periods::clip_to_day(&segment, day, end);
        ensure!(
            clip.is_some() == should_clip,
            "clip_to_day disagreed for {started}..{ended}"
        );
        if let Some(clip) = clip {
            ensure!(
                clip.start_ms == expected_start
                    && clip.end_ms == expected_end
                    && clip.clipped_start == (started < start)
                    && clip.clipped_end == (ended > end),
                "clip boundary mismatch"
            );
            let expected_focus = if kind == focus_periods::FOCUS {
                expected_end - expected_start
            } else {
                0
            };
            ensure!(
                clip.focus_ms() == expected_focus
                    && clip.pause_ms() == (expected_end - expected_start - expected_focus),
                "clip focus/pause totals mismatch"
            );
            let hours = focus_periods::hourly_focus(std::slice::from_ref(&segment), day, end);
            let focus_total: u64 = hours.iter().map(|hour| hour.focus_ms).sum();
            let duration_total: u64 = hours.iter().map(|hour| hour.duration_ms).sum();
            let elapsed_total: u64 = hours.iter().map(|hour| hour.elapsed_ms).sum();
            ensure!(
                focus_total == clip.focus_ms()
                    && duration_total == end - start
                    && elapsed_total == end - start,
                "hourly focus did not partition the clipped day"
            );
            clipped += 1;
        }
    }
    let evidence = root.join("history-study-day-properties.json");
    fs::write(
        &evidence,
        serde_json::to_vec_pretty(&json!({
            "seed": SEED,
            "minute_checks": checked,
            "clipped_segments": clipped,
            "day": day,
        }))?,
    )?;
    results.push(json!({
        "workflow": "学习日 04:00 边界穷举 → 日界线裁剪 → 24 小时焦点分区",
        "passed": true,
        "minute_checks": checked,
        "clipped_segments": clipped,
        "evidence": "history-study-day-properties.json"
    }));
    Ok(())
}

fn make_cue(start_ms: u64, end_ms: u64, text: &str) -> subtitles::Cue {
    subtitles::Cue {
        start: start_ms as f64 / 1000.,
        end: end_ms as f64 / 1000.,
        text: text.into(),
        track: None,
    }
}

fn subtitle_properties(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let mut rng = Lcg(SEED ^ 0x44);
    let ascii_words = ["Hello", "world", "café", "Δ", "123", "subtitle"];
    let chinese_words = ["学习", "中文", "字幕"];
    let translations = ["你好", "世界", "学习资料", "字幕", "测试"];
    let mut checked = 0usize;
    for round in 0..70u64 {
        let count = rng.range(1, 6) as usize;
        let mut cues = vec![];
        let mut cursor = rng.below(2000);
        for index in 0..count {
            let start = cursor + rng.below(500);
            let end = start + rng.range(10, 3000);
            // Keep at least one ASCII-only cue so both tracks exist; a line
            // containing any Chinese character is classified as translation.
            let pool: &[&str] = if index == 0 || rng.below(2) == 0 {
                &ascii_words
            } else {
                &chinese_words
            };
            let mut text = String::new();
            for word_index in 0..rng.range(1, 4) {
                if word_index > 0 {
                    text.push(' ');
                }
                text.push_str(pool[rng.below(pool.len() as u64) as usize]);
            }
            cues.push(make_cue(start, end, &text));
            cursor = end;
            if index + 1 == count {
                break;
            }
        }
        // SRT round-trip preserves integer-millisecond boundaries and text.
        let restored = subtitles::parse(&subtitles::srt(&cues));
        ensure!(
            restored.len() == cues.len(),
            "SRT round-trip lost cues in round {round}"
        );
        for (original, parsed) in cues.iter().zip(&restored) {
            ensure!(
                (parsed.start - original.start).abs() < 1e-9
                    && (parsed.end - original.end).abs() < 1e-9
                    && parsed.text == original.text
                    && parsed.track.is_none(),
                "SRT round-trip drifted in round {round}"
            );
        }
        // Selection edges match the exact first/last overlapping word.
        let first = (cues[0].start * 1000.) as u64;
        let last = (cues.last().unwrap().end * 1000.) as u64;
        let a = (first.saturating_sub(500) + rng.below(last - first + 1000)) as f64 / 1000.;
        let b = a + rng.range(50, 2000) as f64 / 1000.;
        let mut hits = vec![];
        for (cue_index, cue) in cues.iter().enumerate() {
            for (word_index, word) in subtitles::words(cue).iter().enumerate() {
                if word.end > a && word.start < b {
                    hits.push((cue_index, word_index, word.start, word.end));
                }
            }
        }
        let edges = subtitles::selection_edges(&cues, Some(a), Some(b));
        ensure!(
            edges.is_some() != hits.is_empty(),
            "selection edges disagreed with overlapping words in round {round}"
        );
        if let Some(edges) = edges {
            let first_hit = hits.first().context("selection hit")?;
            let last_hit = hits.last().context("selection hit")?;
            ensure!(
                edges.start.cue == first_hit.0
                    && edges.end.cue == last_hit.0
                    && edges.start.word == first_hit.1
                    && edges.end.word == last_hit.1
                    && edges.start.fraction.is_finite()
                    && edges.end.fraction.is_finite()
                    && (0. ..=1.).contains(&edges.start.fraction)
                    && (0. ..=1.).contains(&edges.end.fraction),
                "selection edge indices or fractions are invalid"
            );
        }
        // Bilingual merge preserves both tracks and is idempotent.
        let incoming = cues
            .iter()
            .enumerate()
            .map(|(cue_index, cue)| subtitles::Cue {
                start: cue.start,
                end: cue.end,
                text: translations[(cue_index + round as usize) % translations.len()].into(),
                track: None,
            })
            .collect::<Vec<_>>();
        let merged = subtitles::merge(&cues, &incoming, true)?;
        ensure!(
            !merged.is_empty()
                && subtitles::has_translation(&merged, TargetLang::Zh)
                && !subtitles::languages(&merged).0.is_empty()
                && !subtitles::languages(&merged).1.is_empty(),
            "bilingual merge lost a track in round {round}"
        );
        let again = subtitles::merge(&merged, &incoming, true)?;
        ensure!(
            subtitles::srt(&again) == subtitles::srt(&merged),
            "bilingual merge is not idempotent in round {round}"
        );
        let reparsed = subtitles::parse(&subtitles::srt(&merged));
        ensure!(
            reparsed.len() == merged.len()
                && reparsed
                    .iter()
                    .zip(&merged)
                    .all(|(left, right)| left.text == right.text && left.track == right.track),
            "bilingual marker did not survive SRT round-trip in round {round}"
        );
        checked += 1;
    }
    let evidence = root.join("history-subtitle-properties.json");
    fs::write(
        &evidence,
        serde_json::to_vec_pretty(&json!({"rounds":checked,"seed":SEED}))?,
    )?;
    results.push(json!({
        "workflow": "字幕生成组合 → SRT 往返 → 选中词边界精确匹配 → 双语合并幂等与轨道往返",
        "passed": true,
        "rounds": checked,
        "evidence": "history-subtitle-properties.json"
    }));
    Ok(())
}

fn local_commit_properties(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let mut cases = vec![];
    // Successful multi-kind commit publishes all files and the SQL marker.
    let commit_root = root.join("history-local-commit");
    let lib = Library::open(commit_root.clone())?;
    fs::create_dir_all(commit_root.join("media"))?;
    fs::write(commit_root.join("staged-new.tmp"), b"new bytes")?;
    fs::write(commit_root.join("staged-replace.tmp"), b"replacement")?;
    fs::write(commit_root.join("media/existing.txt"), b"old bytes")?;
    fs::write(commit_root.join("media/remove.txt"), b"remove me")?;
    fs::write(commit_root.join("media/adopt.txt"), b"already here")?;
    local_commit::commit(
        &commit_root,
        vec![
            FileChange {
                kind: Kind::Create,
                target: PathBuf::from("media/new.txt"),
                staged: Some(PathBuf::from("staged-new.tmp")),
                had_target: false,
            },
            FileChange {
                kind: Kind::Replace,
                target: PathBuf::from("media/existing.txt"),
                staged: Some(PathBuf::from("staged-replace.tmp")),
                had_target: false,
            },
            FileChange {
                kind: Kind::Remove,
                target: PathBuf::from("media/remove.txt"),
                staged: None,
                had_target: false,
            },
            FileChange {
                kind: Kind::Adopt,
                target: PathBuf::from("media/adopt.txt"),
                staged: None,
                had_target: false,
            },
        ],
        |tx| {
            tx.execute(
                "INSERT INTO app_settings(key,value) VALUES('history-local-commit','ok')",
                [],
            )?;
            Ok(())
        },
    )?;
    ensure!(
        fs::read(commit_root.join("media/new.txt"))? == b"new bytes"
            && fs::read(commit_root.join("media/existing.txt"))? == b"replacement"
            && !commit_root.join("media/remove.txt").exists()
            && fs::read(commit_root.join("media/adopt.txt"))? == b"already here"
            && lib.setting("history-local-commit")? == "ok"
            && !local_commit::has_pending(&commit_root),
        "successful commit did not publish, remove, adopt, persist and clean"
    );
    cases.push(json!({"case":"create/replace/remove/adopt + SQL commit","passed":true}));

    // SQL failure rolls every file back and never leaves a marker.
    let failure_root = root.join("history-local-commit-failure");
    let failure_lib = Library::open(failure_root.clone())?;
    fs::create_dir_all(failure_root.join("media"))?;
    fs::write(failure_root.join("staged-create.tmp"), b"should roll back")?;
    fs::write(failure_root.join("staged-replace.tmp"), b"also roll back")?;
    fs::write(failure_root.join("media/keep.txt"), b"keep me")?;
    let failed = local_commit::commit(
        &failure_root,
        vec![
            FileChange {
                kind: Kind::Create,
                target: PathBuf::from("media/new-fail.txt"),
                staged: Some(PathBuf::from("staged-create.tmp")),
                had_target: false,
            },
            FileChange {
                kind: Kind::Replace,
                target: PathBuf::from("media/keep.txt"),
                staged: Some(PathBuf::from("staged-replace.tmp")),
                had_target: false,
            },
        ],
        |_| anyhow::bail!("history fixture SQL failure"),
    );
    ensure!(
        failed.is_err()
            && !failure_root.join("media/new-fail.txt").exists()
            && fs::read(failure_root.join("media/keep.txt"))? == b"keep me"
            && failure_lib
                .setting("history-local-commit")
                .unwrap_or_default()
                .is_empty()
            && !local_commit::has_pending(&failure_root),
        "SQL failure leaked published files or a marker"
    );
    let markers: i64 =
        failure_lib
            .db()?
            .query_row("SELECT COUNT(*) FROM local_commit_markers", [], |row| {
                row.get(0)
            })?;
    ensure!(markers == 0, "failed commit left a durable marker");
    cases.push(json!({"case":"SQL failure full file rollback","passed":true}));

    // Invalid targets are rejected before publication. Valid staged bytes and
    // the rejection reason prove the failure is the path check, not a missing
    // fixture or a swallowed publish error.
    fs::write(failure_root.join("staged-valid-a.tmp"), b"valid staged A")?;
    fs::write(failure_root.join("staged-valid-b.tmp"), b"valid staged B")?;
    for (target, reason) in [
        ("../escape.txt", "提交路径包含"),
        ("clarora.db", "提交路径指向资料库内部文件"),
        (".local-commit/journal.json", "提交路径指向资料库内部文件"),
    ] {
        let rejected = local_commit::commit(
            &failure_root,
            vec![FileChange {
                kind: Kind::Create,
                target: PathBuf::from(target),
                staged: Some(PathBuf::from("staged-valid-a.tmp")),
                had_target: false,
            }],
            |_| Ok(()),
        )
        .expect_err("unsafe commit target was accepted");
        let detail = format!("{rejected:#}");
        ensure!(
            detail.contains(reason),
            "unsafe target {target} failed for the wrong reason: {detail}"
        );
        ensure!(
            failure_root.join("staged-valid-a.tmp").is_file()
                && !failure_root.join("../escape.txt").exists()
                && !local_commit::has_pending(&failure_root)
                && fs::read(failure_root.join("media/keep.txt"))? == b"keep me",
            "rejected target changed state: {target}"
        );
    }
    let duplicate = local_commit::commit(
        &failure_root,
        vec![
            FileChange {
                kind: Kind::Create,
                target: PathBuf::from("media/dup.txt"),
                staged: Some(PathBuf::from("staged-valid-a.tmp")),
                had_target: false,
            },
            FileChange {
                kind: Kind::Create,
                target: PathBuf::from("./media/dup.txt"),
                staged: Some(PathBuf::from("staged-valid-b.tmp")),
                had_target: false,
            },
        ],
        |_| Ok(()),
    )
    .expect_err("duplicate normalized target was accepted");
    let detail = format!("{duplicate:#}");
    ensure!(
        detail.contains("本地提交目标重复")
            && failure_root.join("staged-valid-a.tmp").is_file()
            && failure_root.join("staged-valid-b.tmp").is_file()
            && !failure_root.join("media/dup.txt").exists()
            && !local_commit::has_pending(&failure_root),
        "duplicate target failed for the wrong reason or changed state: {detail}"
    );
    cases.push(json!({"case":"unsafe and duplicate target rejection with valid staged bytes","passed":true}));

    // A cancelled SQL-only commit leaves no marker or pending journal.
    let cancel_root = root.join("history-local-commit-cancel");
    let cancel_lib = Library::open(cancel_root.clone())?;
    let cancel = process::cancel_token();
    cancel.store(true, Ordering::SeqCst);
    let cancelled = local_commit::commit_db(&cancel_root, Some(&cancel), |tx| {
        tx.execute(
            "INSERT INTO app_settings(key,value) VALUES('history-cancelled','no')",
            [],
        )?;
        Ok(())
    });
    ensure!(
        cancelled.is_err()
            && cancel_lib
                .setting("history-cancelled")
                .unwrap_or_default()
                .is_empty()
            && !local_commit::has_pending(&cancel_root),
        "cancelled commit left a marker or pending journal"
    );
    local_commit::commit_db(&cancel_root, None, |tx| {
        tx.execute(
            "INSERT INTO app_settings(key,value) VALUES('history-cancelled','committed')",
            [],
        )?;
        Ok(())
    })?;
    ensure!(
        cancel_lib.setting("history-cancelled")? == "committed"
            && !local_commit::has_pending(&cancel_root),
        "SQL-only commit did not persist"
    );
    cases.push(json!({"case":"cancelled SQL-only commit and retry","passed":true}));

    // Interrupted journals are recovered by the real service: an uncommitted
    // publish rolls back, while a committed operation only finishes cleanup.
    let uncommitted_root = root.join("history-local-commit-recovery-uncommitted");
    let uncommitted_lib = Library::open(uncommitted_root.clone())?;
    fs::create_dir_all(uncommitted_root.join("media"))?;
    fs::write(uncommitted_root.join("media/published.txt"), b"published")?;
    let uncommitted_id = "history-crash-uncommitted";
    let uncommitted_journal = local_commit::Journal {
        id: uncommitted_id.into(),
        changes: vec![FileChange {
            kind: Kind::Create,
            target: PathBuf::from("media/published.txt"),
            staged: Some(PathBuf::from("staged-crash.tmp")),
            had_target: false,
        }],
    };
    let uncommitted_dir = uncommitted_root.join(".local-commit").join(uncommitted_id);
    fs::create_dir_all(&uncommitted_dir)?;
    fs::write(
        uncommitted_dir.join("journal.json"),
        serde_json::to_vec(&uncommitted_journal)?,
    )?;
    ensure!(
        local_commit::has_pending(&uncommitted_root),
        "uncommitted crash fixture is not pending"
    );
    ensure!(
        local_commit::recover(&uncommitted_root)? == 1
            && !uncommitted_root.join("media/published.txt").exists()
            && !local_commit::has_pending(&uncommitted_root),
        "uncommitted journal was not rolled back"
    );
    let _ = uncommitted_lib;
    cases.push(json!({"case":"recover rolls back an uncommitted published file","passed":true}));

    let committed_root = root.join("history-local-commit-recovery-committed");
    let committed_lib = Library::open(committed_root.clone())?;
    fs::create_dir_all(committed_root.join("media"))?;
    let committed_id = "history-crash-committed";
    let committed_journal = local_commit::Journal {
        id: committed_id.into(),
        changes: vec![FileChange {
            kind: Kind::Remove,
            target: PathBuf::from("media/removed.txt"),
            staged: None,
            had_target: true,
        }],
    };
    let committed_dir = committed_root.join(".local-commit").join(committed_id);
    fs::create_dir_all(committed_dir.join("undo"))?;
    fs::write(committed_dir.join("undo/0"), b"removed bytes")?;
    fs::write(
        committed_dir.join("journal.json"),
        serde_json::to_vec(&committed_journal)?,
    )?;
    committed_lib.db()?.execute(
        "INSERT INTO local_commit_markers(operation_id, created_ms) VALUES(?,?)",
        rusqlite::params![committed_id, 1i64],
    )?;
    ensure!(
        local_commit::has_pending(&committed_root),
        "committed crash fixture is not pending"
    );
    ensure!(
        local_commit::recover(&committed_root)? == 1
            && !committed_dir.exists()
            && !committed_root.join("media/removed.txt").exists()
            && !local_commit::has_pending(&committed_root),
        "committed journal was not cleaned up"
    );
    let remaining: i64 = committed_lib.db()?.query_row(
        "SELECT COUNT(*) FROM local_commit_markers WHERE operation_id=?",
        [committed_id],
        |row| row.get(0),
    )?;
    ensure!(remaining == 0, "recovery left a committed marker");
    cases.push(json!({"case":"recover finishes a committed operation and clears its marker","passed":true}));

    let evidence = root.join("history-local-commit-properties.json");
    fs::write(&evidence, serde_json::to_vec_pretty(&cases)?)?;
    results.push(json!({
        "workflow": "本地文件+SQLite 提交：多类型发布、失败全量回滚、非法目标拒绝、取消后无残留",
        "passed": true,
        "cases": cases.len(),
        "evidence": "history-local-commit-properties.json"
    }));
    Ok(())
}

fn packaging_zip_properties(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    use std::io::Read;
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/windows-runtime.py");
    ensure!(
        script.is_file(),
        "packaging fixture is missing: {}",
        script.display()
    );
    let python = ["python3", "python"].into_iter().find(|program| {
        std::process::Command::new(program)
            .args([
                "-c",
                "import sys; raise SystemExit(0 if sys.version_info[0] == 3 else 1)",
            ])
            .output()
            .is_ok_and(|output| output.status.success())
    });
    let Some(python) = python else {
        results.push(json!({
            "workflow": "Windows 打包 ZIP 预 1980 时间戳钳制",
            "passed": false,
            "skipped": "prerequisite: python3 is not available on this host"
        }));
        return Ok(());
    };
    let package_root = root.join("history-packaging-zip/root");
    fs::create_dir_all(&package_root)?;
    let mut expected = BTreeMap::new();
    for year in [1970, 1975, 1979, 1981, 2000, 2038] {
        let name = format!("runtime-{year}.bin");
        let contents = format!("runtime fixture {year}").into_bytes();
        let file_path = package_root.join(&name);
        fs::write(&file_path, &contents)?;
        let utc = chrono::Utc
            .with_ymd_and_hms(year, 7, 1, 12, 0, 0)
            .single()
            .context("invalid packaging fixture timestamp")?;
        let file = fs::File::options().write(true).open(&file_path)?;
        file.set_times(fs::FileTimes::new().set_modified(SystemTime::from(utc)))?;
        expected.insert(name, (contents, Some(year.max(1980) as u16)));
    }
    let archive = root.join("history-packaging-zip/runtime.zip");
    let output = std::process::Command::new(python)
        .arg(&script)
        .arg("zip")
        .arg(&package_root)
        .arg(&archive)
        .output()?;
    ensure!(
        output.status.success(),
        "windows-runtime.py zip rejected a pre-1980 timestamp: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut zip = zip::ZipArchive::new(fs::File::open(&archive)?)?;
    let mut observed = BTreeMap::new();
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        if entry.is_file() {
            let name = entry
                .name()
                .map_err(|error| anyhow::anyhow!("ZIP entry name: {error}"))?
                .into_owned();
            let modified = entry.last_modified().map(|stamp| stamp.year());
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes)?;
            observed.insert(name, (bytes, modified));
        }
    }
    ensure!(
        observed == expected,
        "packaging ZIP did not clamp timestamps or preserve bytes: observed={observed:?}, expected={expected:?}"
    );
    let evidence = root.join("history-packaging-zip.json");
    fs::write(
        &evidence,
        serde_json::to_vec_pretty(&json!({
            "python": python,
            "entry_years": observed.iter().map(|(name, (_, year))| (name, year)).collect::<BTreeMap<_, _>>(),
        }))?,
    )?;
    results.push(json!({
        "workflow": "Windows 打包 ZIP 预 1980 时间戳钳制（真实 CLI，非 Windows 主机）",
        "passed": true,
        "combinations": observed.len(),
        "evidence": "history-packaging-zip.json"
    }));
    Ok(())
}

pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let root = root.join("history-properties");
    fs::create_dir_all(&root)?;
    link_properties(&root, results)?;
    progress_properties(&root, results)?;
    study_day_properties(&root, results)?;
    subtitle_properties(&root, results)?;
    local_commit_properties(&root, results)?;
    packaging_zip_properties(&root, results)?;
    Ok(())
}
