//! Saved clip provenance and subtitle ranges. Rendering consumes this in-memory catalog.
use crate::{
    data::{self, Card, Library, Row, id, now, schema::TABLES, text},
    process::{self, Cancel},
    subtitles::{self, Cue},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::Path,
    sync::atomic::Ordering,
};
const ORIGIN: &str = "clip_origin";
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub page: String,
    pub key: String,
    /// Concrete MediaInstance for new video clips; legacy clips leave it None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
}
impl Source {
    pub fn audio(id: &str) -> Self {
        Self {
            page: "listening".into(),
            key: id.into(),
            instance_id: None,
        }
    }
    pub fn video(path: &Path) -> Self {
        Self {
            page: "video".into(),
            key: path
                .canonicalize()
                .unwrap_or_else(|_| path.to_path_buf())
                .to_string_lossy()
                .into_owned(),
            instance_id: None,
        }
    }
    pub fn video_for(lib: &Library, path: &Path) -> Self {
        let mut source = Self::video(path);
        source.instance_id = crate::video_model::instance_for_path(lib, path)
            .ok()
            .flatten();
        source
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Origin {
    pub source: Source,
    pub start: f64,
    pub end: f64,
    /// B3: the concrete MediaInstance this clip was cut from, when known.
    #[serde(default)]
    pub instance_id: Option<String>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Saved {
    pub kind: String,
    pub id: String,
    pub front: String,
    pub media: String,
    pub start: f64,
    pub end: f64,
}
#[derive(Clone, Debug, Serialize)]
pub struct Range {
    pub saved: Saved,
    pub start: f64,
    pub end: f64,
    pub inferred: bool,
}
impl Range {
    pub fn overlaps(&self, start: f64, end: f64) -> bool {
        self.start < end - 0.001 && self.end > start + 0.001
    }
}
#[derive(Default)]
pub struct Catalog {
    cards: Vec<(Saved, Option<Origin>)>,
}
fn origin_id(kind: &str, id: &str) -> String {
    format!("clip-origin:{kind}:{id}")
}
fn table(kind: &str) -> Result<&'static str> {
    match kind {
        "clip" => Ok("clip_cards"),
        "video" => Ok("video_clips"),
        _ => anyhow::bail!("不是片段闪卡"),
    }
}
/// Read the provenance of one clip/video flashcard. Legacy clips created before
/// provenance existed simply return `None`.
pub fn origin_for_card(lib: &Library, card_kind: &str, card_id: &str) -> Result<Option<Origin>> {
    if !matches!(card_kind, "clip" | "video") {
        return Ok(None);
    }
    let rows = lib.rows(
        "SELECT payload FROM ai_records WHERE id=? AND kind='clip_origin'",
        &[origin_id(card_kind, card_id).into()],
    )?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    let mut origin: Origin =
        serde_json::from_str(&text(row, "payload")).context("片段来源数据损坏")?;
    if origin.source.page == "video" {
        let instance = origin
            .source
            .instance_id
            .clone()
            .or(origin.instance_id.clone());
        origin.source = Source::video(Path::new(&origin.source.key));
        origin.source.instance_id = instance;
    }
    Ok(Some(origin))
}
impl Catalog {
    pub fn load(lib: &Library) -> Result<Self> {
        let origins = lib
            .rows(
                "SELECT id,payload FROM ai_records WHERE kind='clip_origin'",
                &[],
            )?
            .into_iter()
            .map(|r| {
                let mut origin = serde_json::from_str::<Origin>(&text(&r, "payload"))
                    .context("片段来源数据损坏")?;
                if origin.source.page == "video" {
                    let instance = origin
                        .source
                        .instance_id
                        .clone()
                        .or(origin.instance_id.clone());
                    origin.source = Source::video(Path::new(&origin.source.key));
                    origin.source.instance_id = instance;
                }
                Ok((text(&r, "id"), origin))
            })
            .collect::<Result<BTreeMap<_, _>>>()?;
        let mut cards = vec![];
        for (kind, table, media) in [
            ("clip", "clip_cards", "audio_uri"),
            ("video", "video_clips", "video_uri"),
        ] {
            for r in lib.list(table)? {
                let id = text(&r, "id");
                let origin = origins.get(&origin_id(kind, &id)).cloned();
                cards.push((
                    Saved {
                        kind: kind.into(),
                        id,
                        front: text(&r, "en_text"),
                        media: text(&r, media),
                        start: r.get("start_ms").and_then(Value::as_f64).unwrap_or(0.) / 1000.,
                        end: r.get("end_ms").and_then(Value::as_f64).unwrap_or(0.) / 1000.,
                    },
                    origin,
                ));
            }
        }
        Ok(Self { cards })
    }
    pub fn ranges(&self, source: &Source, cues: &[Cue], media: &str) -> Vec<Range> {
        let words = cues.iter().flat_map(subtitles::words).collect::<Vec<_>>();
        let normalized = words.iter().map(|w| normalize(&w.text)).collect::<Vec<_>>();
        let mut ranges = vec![];
        for (saved, origin) in &self.cards {
            if (source.page == "listening") != (saved.kind == "clip") {
                continue;
            }
            let found = if let Some(origin) = origin {
                if source.instance_id.is_some()
                    && origin.instance_id.is_some()
                    && source.instance_id != origin.instance_id
                {
                    continue;
                }
                if origin.source.page != source.page
                    || origin.source.key != source.key
                    || !origin.start.is_finite()
                    || !origin.end.is_finite()
                    || origin.start < 0.
                    || origin.end <= origin.start
                {
                    continue;
                }
                Some((origin.start, origin.end, false))
            } else if source.page == "listening" && saved.media == media && saved.end > saved.start
            {
                Some((saved.start, saved.end, false))
            } else {
                let tokens = saved
                    .front
                    .split_whitespace()
                    .map(normalize)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>();
                if tokens.is_empty() || tokens.len() > normalized.len() {
                    continue;
                }
                let hits = normalized
                    .windows(tokens.len())
                    .enumerate()
                    .filter(|(_, s)| *s == tokens.as_slice())
                    .map(|(i, _)| i)
                    .take(2)
                    .collect::<Vec<_>>();
                if hits.len() == 1 {
                    let i = hits[0];
                    Some((words[i].start, words[i + tokens.len() - 1].end, true))
                } else {
                    None
                }
            };
            if let Some((start, end, inferred)) = found {
                ranges.push(Range {
                    saved: saved.clone(),
                    start,
                    end,
                    inferred,
                })
            }
        }
        ranges
    }
}
fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// A word's playback interval in an audio clip card's own media timeline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardWordSpan {
    pub start: f64,
    pub end: f64,
}

/// Contextual phrase window around a clicked word for local loop practice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WordLoopWindow {
    pub word_start: usize,
    pub word_end: usize,
    pub start: f64,
    pub end: f64,
}

fn ends_clause(token: &str) -> bool {
    let trimmed = token.trim_end_matches(|c: char| {
        matches!(
            c,
            '"' | '\'' | ')' | ']' | '}' | '”' | '’' | '»' | '」' | '』' | '）'
        )
    });
    trimmed.ends_with(|c: char| {
        matches!(
            c,
            ',' | '.' | ';' | ':' | '!' | '?' | '—' | '–' | '，' | '。' | '；' | '：' | '！' | '？'
        )
    })
}

/// Compute a contextual phrase window around `word_index` (roughly `[i-1..=i+1]`,
/// stopping at clause punctuation and expanding up to 5 words if shorter than
/// 1.0s), with small pre/post padding clamped to `[card_start, card_end]`.
pub fn contextual_word_window(
    front: &str,
    spans: &[CardWordSpan],
    word_index: usize,
    card_start: f64,
    card_end: f64,
) -> Option<WordLoopWindow> {
    let tokens = front.split_whitespace().collect::<Vec<_>>();
    if tokens.len() != spans.len() || word_index >= spans.len() {
        return None;
    }
    let last = spans.len() - 1;
    let mut lo = word_index;
    let mut hi = word_index;
    if lo > 0 && !ends_clause(tokens[lo - 1]) {
        lo -= 1;
    }
    if hi < last && !ends_clause(tokens[hi]) {
        hi += 1;
    }
    const MIN_PHRASE_SECS: f64 = 1.0;
    const MAX_PHRASE_WORDS: usize = 5;
    while (spans[hi].end - spans[lo].start) < MIN_PHRASE_SECS && (hi - lo + 1) < MAX_PHRASE_WORDS {
        let can_right = hi < last && !ends_clause(tokens[hi]);
        let can_left = lo > 0 && !ends_clause(tokens[lo - 1]);
        if can_right {
            hi += 1;
        } else if can_left {
            lo -= 1;
        } else {
            break;
        }
    }
    let min_start = card_start.max(0.);
    let max_end = if card_end.is_finite() && card_end > min_start {
        card_end
    } else {
        spans[last].end.max(spans[hi].end)
    };
    let mut start = (spans[lo].start - 0.12).max(min_start);
    let mut end = (spans[hi].end + 0.15).min(max_end);
    if end <= start + 0.05 {
        start = spans[lo]
            .start
            .clamp(min_start, (max_end - 0.05).max(min_start));
        end = spans[hi].end.max(start + 0.05).min(max_end);
    }
    Some(WordLoopWindow {
        word_start: lo,
        word_end: hi,
        start,
        end,
    })
}

fn same_media(first: &str, second: &str) -> bool {
    if first == second {
        return true;
    }
    match (fs::canonicalize(first), fs::canonicalize(second)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn clipped_audio_words(cues: &[Cue], start: f64, end: f64) -> Vec<subtitles::Word> {
    cues.iter()
        .filter(|cue| cue.end > start && cue.start < end)
        .cloned()
        .collect::<Vec<_>>()
        .iter()
        .flat_map(subtitles::words)
        .filter(|word| word.end > start + 0.0001 && word.start < end - 0.0001)
        .collect()
}

fn proportional_card_word_spans(
    front: &str,
    tokens: &[&str],
    start: f64,
    end: f64,
) -> Vec<CardWordSpan> {
    let total = front.chars().count().max(1) as f64;
    let span = (end - start).max(0.);
    let mut cursor = 0;
    tokens
        .iter()
        .map(|token| {
            let offset = front[cursor..]
                .find(*token)
                .map(|index| index + cursor)
                .unwrap_or(cursor);
            let before = front[..offset].chars().count() as f64;
            cursor = offset + token.len();
            let length = token.chars().count() as f64;
            CardWordSpan {
                start: start + span * before / total,
                end: start + span * (before + length) / total,
            }
        })
        .collect()
}

fn resolved_card_word_spans(
    lib: &Library,
    card: &Card,
    tokens: &[&str],
    range_start: f64,
    range_end: f64,
) -> Option<Vec<CardWordSpan>> {
    if card.kind != "clip" {
        return None;
    }
    let origin = origin_for_card(lib, &card.kind, &card.id)
        .ok()
        .flatten()
        .filter(|origin| {
            origin.source.page == "listening"
                && origin.start.is_finite()
                && origin.end.is_finite()
                && origin.end > origin.start
        });
    let (audio_id, source_start, source_end, origin_start) = if let Some(origin) = &origin {
        (
            origin.source.key.clone(),
            origin.start,
            origin.end,
            Some(origin.start),
        )
    } else {
        let rest = card.id.strip_prefix("segment:")?;
        let (audio_id, _) = rest.rsplit_once(':')?;
        (audio_id.to_string(), card.start, card.end, None)
    };
    if !source_start.is_finite() || !source_end.is_finite() || source_end <= source_start {
        return None;
    }
    let rows = lib
        .rows(
            "SELECT audio_uri,subtitle_uri FROM listening_audios WHERE id=?",
            &[audio_id.into()],
        )
        .ok()?;
    let row = rows.first()?;
    let subtitle_uri = text(row, "subtitle_uri");
    if subtitle_uri.is_empty() {
        return None;
    }
    let body = fs::read_to_string(&subtitle_uri).ok()?;
    let cues = subtitles::parse_saved(&body, &subtitle_uri);
    let source_words = clipped_audio_words(&cues, source_start, source_end);
    if source_words.len() != tokens.len() {
        return None;
    }
    if !tokens
        .iter()
        .zip(source_words.iter())
        .all(|(front, source)| normalize(front) == normalize(&source.text))
    {
        return None;
    }
    let media_is_source = same_media(&card.media, &text(row, "audio_uri"));
    if origin.is_none() && !media_is_source {
        return None;
    }
    let offset = if media_is_source { 0. } else { origin_start? };
    let has_range = range_end > range_start;
    let max_start = if has_range {
        (range_end - 0.001).max(range_start)
    } else {
        f64::INFINITY
    };
    Some(
        source_words
            .iter()
            .map(|word| {
                let mut start = (word.start - offset).max(0.);
                let mut end = (word.end - offset).max(start);
                if has_range {
                    start = start.clamp(range_start, max_start);
                    end = end.clamp(start, range_end.max(start));
                }
                CardWordSpan { start, end }
            })
            .collect(),
    )
}

/// Resolve one playable span per whitespace-separated word of an audio clip
/// card's front text, in that card's media timeline. Provenance plus the source
/// SRT is used when it still matches the front; edited/legacy cards fall back
/// to character-proportional interpolation over the stored clip range.
pub fn audio_card_word_spans(lib: &Library, card: &Card, media_duration: f64) -> Vec<CardWordSpan> {
    let tokens = card.front.split_whitespace().collect::<Vec<_>>();
    if tokens.is_empty() {
        return vec![];
    }
    let card_start = card.start.max(0.);
    let card_end = if card.end.is_finite() && card.end > card.start {
        card.end
    } else if media_duration.is_finite() && media_duration > card_start {
        media_duration
    } else {
        0.
    };
    if let Some(spans) = resolved_card_word_spans(lib, card, &tokens, card_start, card_end) {
        return spans;
    }
    proportional_card_word_spans(&card.front, &tokens, card_start, card_end)
}
#[allow(clippy::too_many_arguments)]
pub fn save(
    lib: &Library,
    source: Source,
    path: &Path,
    a: f64,
    b: f64,
    front: &str,
    back: &str,
    cancel: &Cancel,
) -> Result<Saved> {
    ensure!(
        a.is_finite() && b.is_finite() && a >= 0. && b > a,
        "请设置有效片段范围"
    );
    ensure!(!front.trim().is_empty(), "片段原文不能为空");
    ensure!(
        ["listening", "video"].contains(&source.page.as_str()) && !source.key.is_empty(),
        "片段来源无效"
    );
    let kind = if source.page == "listening" {
        "clip"
    } else {
        "video"
    };
    let key = id();
    let output = lib.root.join("media").join(format!("{key}.mp4"));
    let mut source = source;
    let result = (|| {
        process::clip(path, &output, a, b, cancel)?;
        ensure!(!cancel.load(Ordering::SeqCst), "已取消");
        let mut db = lib.db()?;
        let tx = db.transaction()?;
        let instance_id = if kind == "video" {
            crate::video_model::instance_for_path(lib, path)
                .ok()
                .flatten()
        } else {
            None
        };
        let row = if kind == "clip" {
            json!({"id":key,"en_text":front,"zh_text":back,"audio_uri":output.to_string_lossy(),"start_ms":0,"end_ms":((b-a)*1000.) as u64,"created_at":now()})
        } else {
            json!({"id":key,"en_text":front,"zh_text":back,"video_uri":output.to_string_lossy(),"created_at":now()})
        };
        data::insert(
            &tx,
            table(kind)?,
            row.as_object().context("片段记录无效")?,
            false,
        )?;
        source.instance_id = instance_id.clone();
        let payload = serde_json::to_string(&Origin {
            source,
            start: a,
            end: b,
            instance_id,
        })?;
        data::insert(
            &tx,
            "ai_records",
            json!({"id":origin_id(kind,&key),"kind":ORIGIN,"payload":payload,"created_at":now()})
                .as_object()
                .context("片段来源记录无效")?,
            false,
        )?;
        ensure!(!cancel.load(Ordering::SeqCst), "已取消");
        tx.commit()?;
        Ok(Saved {
            kind: kind.into(),
            id: key,
            front: front.into(),
            media: output.to_string_lossy().into_owned(),
            start: 0.,
            end: b - a,
        })
    })();
    if result.is_err() {
        let _ = fs::remove_file(output);
    }
    result
}
/// Remove the card, schedule, favorite and provenance atomically; retain all media.
pub fn remove(lib: &Library, saved: &Saved) -> Result<()> {
    let mut db = lib.db()?;
    let tx = db.transaction()?;
    tx.execute(
        &format!("DELETE FROM {} WHERE id=?", table(&saved.kind)?),
        [&saved.id],
    )?;
    tx.execute(
        "DELETE FROM review_schedule WHERE card_kind=? AND card_id=?",
        rusqlite::params![saved.kind, saved.id],
    )?;
    tx.execute(
        "DELETE FROM discover_favorites WHERE key=?",
        [format!("{}:{}", saved.kind, saved.id)],
    )?;
    tx.execute(
        "DELETE FROM ai_records WHERE id=? AND kind='clip_origin'",
        [origin_id(&saved.kind, &saved.id)],
    )?;
    tx.commit()?;
    Ok(())
}
/// Delete one exported clip file after its database rows are gone. Only files
/// inside this library's media directory are candidates, and only when no table
/// still references the exact path, so a shared source audio is never removed.
pub fn prune_clip_media(lib: &Library, path: &Path) -> Result<()> {
    let Ok(media) = lib.root.join("media").canonicalize() else {
        return Ok(());
    };
    let Ok(file) = path.canonicalize() else {
        return Ok(());
    };
    if file.parent() != Some(media.as_path()) || !file.is_file() {
        return Ok(());
    }
    let db = lib.db()?;
    for candidate in [path.to_string_lossy(), file.to_string_lossy()] {
        for spec in TABLES {
            for column in spec.media {
                let count: i64 = db.query_row(
                    &format!("SELECT COUNT(*) FROM {} WHERE {}=?1", spec.name, column),
                    [candidate.as_ref()],
                    |row| row.get(0),
                )?;
                if count > 0 {
                    return Ok(());
                }
            }
        }
    }
    match fs::remove_file(&file) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}
/// Map only known media references. Provenance must never add/upload a source video.
/// Rebind saved clip provenance when a source-only video is linked to a local file.
pub fn relocate_video_source(lib: &Library, old: &Path, new: &Path) -> Result<()> {
    let old = Source::video(old).key;
    let new = Source::video(new).key;
    if old == new {
        return Ok(());
    }
    let mut db = lib.db()?;
    let tx = db.transaction()?;
    let rows = data::query_rows(
        &tx,
        "SELECT id,payload FROM ai_records WHERE kind='clip_origin'",
        &[],
    )?;
    for row in rows {
        let mut origin: Origin = serde_json::from_str(&text(&row, "payload"))?;
        if origin.source.page == "video" && origin.source.key == old {
            origin.source.key = new.clone();
            origin.instance_id = crate::video_model::instance_for_path(lib, Path::new(&new))
                .ok()
                .flatten();
            origin.source.instance_id = origin.instance_id.clone();
            tx.execute(
                "UPDATE ai_records SET payload=? WHERE id=?",
                rusqlite::params![serde_json::to_string(&origin)?, text(&row, "id")],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub fn map_sources(
    data: &mut BTreeMap<String, Vec<Row>>,
    mapped: &HashMap<String, String>,
) -> Result<()> {
    for row in data
        .get_mut("ai_records")
        .into_iter()
        .flatten()
        .filter(|r| text(r, "kind") == ORIGIN)
    {
        let mut origin: Origin = serde_json::from_str(&text(row, "payload"))?;
        if origin.source.page == "video"
            && let Some(key) = mapped.get(&origin.source.key)
        {
            origin.source.key = key.clone();
            row.insert("payload".into(), json!(serde_json::to_string(&origin)?));
        }
    }
    Ok(())
}
pub fn map_audio(row: &mut Row, mapping: &HashMap<(String, String), String>) -> Result<()> {
    if text(row, "kind") != ORIGIN {
        return Ok(());
    }
    let mut origin: Origin = serde_json::from_str(&text(row, "payload"))?;
    if origin.source.page == "listening"
        && let Some(key) = mapping.get(&("audio".into(), origin.source.key.clone()))
    {
        origin.source.key = key.clone();
        row.insert("payload".into(), json!(serde_json::to_string(&origin)?));
    }
    Ok(())
}

#[cfg(test)]
mod word_loop_tests {
    use super::*;

    fn make_spans(durations: &[f64]) -> Vec<CardWordSpan> {
        let mut cursor = 0.0;
        durations
            .iter()
            .map(|&d| {
                let span = CardWordSpan {
                    start: cursor,
                    end: cursor + d,
                };
                cursor += d;
                span
            })
            .collect()
    }

    #[test]
    fn contextual_window_picks_neighbors_and_pads_within_card_bounds() {
        let front = "It looks like it may be cold today.";
        let spans = make_spans(&[0.3, 0.4, 0.4, 0.3, 0.4, 0.3, 0.5, 0.6]);
        // Click "may" (index 4): neighbors [3..=5] = "it may be" (1.0s)
        let win = contextual_word_window(front, &spans, 4, 0.0, 3.2).unwrap();
        assert_eq!((win.word_start, win.word_end), (3, 5));
        assert!((win.start - (spans[3].start - 0.12)).abs() < 1e-6);
        assert!((win.end - (spans[5].end + 0.15)).abs() < 1e-6);
    }

    #[test]
    fn contextual_window_respects_clause_punctuation() {
        let front = "Wait, it is very good.";
        let spans = make_spans(&[0.5, 0.3, 0.3, 0.4, 0.5]);
        // Click "it" (index 1): must not cross "Wait,"
        let win = contextual_word_window(front, &spans, 1, 0.0, 2.0).unwrap();
        assert_eq!(win.word_start, 1);
        // "it is" is 0.6s < 1.0s, so expands right to "very" (1.0s)
        assert_eq!(win.word_end, 3);
    }

    #[test]
    fn contextual_window_clamps_at_start_and_end_of_card() {
        let front = "Hello world";
        let spans = make_spans(&[0.5, 0.6]);
        let win = contextual_word_window(front, &spans, 0, 0.0, 1.1).unwrap();
        assert_eq!((win.word_start, win.word_end), (0, 1));
        assert_eq!(win.start, 0.0);
        assert_eq!(win.end, 1.1);
    }
}
