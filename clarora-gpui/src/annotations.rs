//! Media-agnostic timestamped annotations anchored to subtitle text.
//!
//! Stored in `ai_records(kind = 'media_annotations')` with zero schema
//! migration. Rows carry `target_kind`/`target_id` so the same model works for
//! audio today and video later. Restoring a backup into a library that already
//! owns a same-named audio remaps audio IDs; [`map_audio`] keeps annotations
//! attached during that merge.
use crate::{
    data::{Library, Row, now, text},
    documents,
    subtitles::{self, Cue},
    ui_language::UiLang,
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{collections::BTreeMap, collections::HashMap, ops::Range};

pub const KIND: &str = "media_annotations";
pub const AUDIO: &str = "audio";
/// Flashcard targets reuse the same annotation table, so phrase notes get the
/// same backup, cloud sync and restore path as audio annotations.
pub const CARD: &str = "card";
/// One whole-card note per flashcard, stored beside annotations in `ai_records`.
pub const CARD_NOTE_KIND: &str = "card_note";

/// Stable annotation/note target for one flashcard; no timestamps because a
/// card phrase has no timeline position.
pub fn card_target_id(card_kind: &str, card_id: &str) -> String {
    format!("{card_kind}:{card_id}")
}

fn card_note_id(card_kind: &str, card_id: &str) -> String {
    format!("card-note:{card_kind}:{card_id}")
}

/// Read the whole-card note. Missing, empty and corrupt rows all read as an
/// empty note so a broken backup can never stop the review page from opening.
pub fn load_card_note(lib: &Library, card_kind: &str, card_id: &str) -> Result<String> {
    if card_kind.trim().is_empty() || card_id.trim().is_empty() {
        return Ok(String::new());
    }
    let rows = lib.rows(
        "SELECT payload FROM ai_records WHERE id = ?1 AND kind = ?2",
        &[
            card_note_id(card_kind, card_id).into(),
            CARD_NOTE_KIND.to_string().into(),
        ],
    )?;
    let Some(row) = rows.first() else {
        return Ok(String::new());
    };
    let payload = text(row, "payload");
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&payload) else {
        eprintln!("跳过损坏的整卡笔记记录：{payload}");
        return Ok(String::new());
    };
    Ok(value
        .get("content")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string())
}

/// Insert, update or delete one whole-card note. Blank notes remove the row so
/// the table never keeps empty placeholder records.
pub fn save_card_note(lib: &Library, card_kind: &str, card_id: &str, note: &str) -> Result<()> {
    ensure!(
        !card_kind.trim().is_empty() && !card_id.trim().is_empty(),
        "卡片目标无效"
    );
    let id = card_note_id(card_kind, card_id);
    let body = note.trim();
    let mut db = lib.db()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if body.is_empty() {
        tx.execute(
            "DELETE FROM ai_records WHERE id = ?1 AND kind = ?2",
            params![id, CARD_NOTE_KIND],
        )?;
    } else {
        let payload = json!({
            "target_kind": card_kind,
            "target_id": card_id,
            "title": card_target_id(card_kind, card_id),
            "content": body,
        });
        tx.execute(
            "INSERT INTO ai_records(id, kind, payload, created_at)
             VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET kind = excluded.kind, payload = excluded.payload",
            params![id, CARD_NOTE_KIND, payload.to_string(), now()],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Format one flashcard, its whole-card note and phrase annotations for the
/// clipboard. Mirrors the audio note export so both feel like one feature.
pub fn export_card_markdown(
    front: &str,
    back: &str,
    card_note: &str,
    annotations: &[Annotation],
    ui: UiLang,
) -> String {
    let mut out = String::new();
    let (title, front_label, back_label, note_label, annotation_label) = match ui {
        UiLang::Zh => (
            "# 闪卡笔记",
            "## 原文",
            "## 释义",
            "## 整卡笔记",
            "## 短语批注",
        ),
        UiLang::Es => (
            "# Notas de la tarjeta",
            "## Texto original",
            "## Significado",
            "## Nota de la tarjeta",
            "## Notas de expresiones",
        ),
    };
    out.push_str(title);
    out.push_str("\n\n");
    out.push_str(front_label);
    out.push_str("\n\n");
    let front = front.trim();
    if front.is_empty() {
        out.push_str(ui.text("（暂无原文）", "(Sin texto)"));
    } else {
        out.push_str(front);
    }
    out.push_str("\n\n");
    out.push_str(back_label);
    out.push_str("\n\n");
    let back = back.trim();
    if back.is_empty() {
        out.push_str(ui.text("（暂无释义）", "(Sin significado)"));
    } else {
        out.push_str(back);
    }
    out.push_str("\n\n");
    out.push_str(note_label);
    out.push_str("\n\n");
    let note = card_note.trim();
    if note.is_empty() {
        out.push_str(ui.text("（暂无笔记）", "(Sin nota)"));
    } else {
        out.push_str(note);
    }
    out.push_str("\n\n");
    out.push_str(annotation_label);
    out.push_str("\n\n");
    if annotations.is_empty() {
        out.push_str(ui.text("（暂无批注）", "(Sin notas)"));
    }
    for annotation in annotations {
        let note = annotation.note.trim().replace('\n', " ");
        out.push_str(&format!("- **{}** — {}\n", annotation.quote.trim(), note));
    }
    out
}

/// One note attached to a quoted span of a media transcript.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    pub id: String,
    pub target_kind: String,
    pub target_id: String,
    pub start: f64,
    pub end: f64,
    pub quote: String,
    #[serde(default)]
    pub cue_text: String,
    pub note: String,
    pub created_at: String,
    pub updated_at: String,
}

/// A resolved subtitle span used to create or update an annotation.
#[derive(Clone, Debug, PartialEq)]
pub struct Anchor {
    pub start: f64,
    pub end: f64,
    pub quote: String,
    pub cue_text: String,
}

impl Annotation {
    pub fn new(target_kind: &str, target_id: &str, anchor: &Anchor, note: &str) -> Self {
        let timestamp = now();
        Self {
            id: crate::data::id(),
            target_kind: target_kind.into(),
            target_id: target_id.into(),
            start: anchor.start,
            end: anchor.end,
            quote: anchor.quote.trim().into(),
            cue_text: anchor.cue_text.trim().into(),
            note: note.trim().into(),
            created_at: timestamp.clone(),
            updated_at: timestamp,
        }
    }

    pub fn anchor(&self) -> Anchor {
        Anchor {
            start: self.start,
            end: self.end,
            quote: self.quote.clone(),
            cue_text: self.cue_text.clone(),
        }
    }
}

fn record_id(id: &str) -> String {
    format!("annotation:{id}")
}

/// Target fields of one persisted annotation payload, tolerant to corrupt rows.
fn target_of(payload: &str) -> Option<(String, String)> {
    let value: serde_json::Value = serde_json::from_str(payload).ok()?;
    Some((
        value.get("target_kind")?.as_str()?.to_owned(),
        value.get("target_id")?.as_str()?.to_owned(),
    ))
}

/// Every annotation for one media target, ordered by timeline position.
pub fn list(lib: &Library, target_kind: &str, target_id: &str) -> Result<Vec<Annotation>> {
    if target_id.trim().is_empty() {
        return Ok(Vec::new());
    }
    // Filter in Rust: `json_extract` in SQLite raises "malformed JSON" for one
    // broken payload and would hide every healthy note of this media.
    let rows = lib.rows(
        "SELECT payload FROM ai_records WHERE kind = ?1",
        &[KIND.to_string().into()],
    )?;
    let mut annotations = Vec::with_capacity(rows.len());
    for row in &rows {
        let payload = text(row, "payload");
        let Some((kind, id)) = target_of(&payload) else {
            eprintln!("跳过损坏的批注记录：无法解析目标字段");
            continue;
        };
        if kind != target_kind || id != target_id {
            continue;
        }
        // One corrupt or future-schema row must not hide every healthy note.
        match serde_json::from_str::<Annotation>(&payload) {
            Ok(annotation) => annotations.push(annotation),
            Err(error) => eprintln!("跳过损坏的批注记录：{error:#}"),
        }
    }
    annotations.sort_by(|a, b| {
        a.start
            .total_cmp(&b.start)
            .then_with(|| a.created_at.cmp(&b.created_at))
    });
    Ok(annotations)
}

/// Insert or replace one annotation atomically.
pub fn save(lib: &Library, annotation: &Annotation) -> Result<()> {
    ensure!(
        !annotation.target_id.trim().is_empty() && !annotation.target_kind.trim().is_empty(),
        "批注目标无效"
    );
    ensure!(
        !annotation.quote.trim().is_empty(),
        "批注引用的短语不能为空"
    );
    ensure!(!annotation.note.trim().is_empty(), "批注内容不能为空");
    let mut db = lib.db()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "INSERT INTO ai_records(id, kind, payload, created_at)
         VALUES(?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO UPDATE SET payload = excluded.payload",
        params![
            record_id(&annotation.id),
            KIND,
            serde_json::to_string(annotation)?,
            annotation.created_at
        ],
    )?;
    tx.commit()?;
    Ok(())
}

pub fn delete(lib: &Library, id: &str) -> Result<()> {
    let mut db = lib.db()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "DELETE FROM ai_records WHERE id = ?1 AND kind = ?2",
        params![record_id(id), KIND],
    )?;
    tx.commit()?;
    Ok(())
}

/// Delete annotations belonging to a target inside an existing transaction.
/// Used by the audio deletion chain so records never outlive their media row.
pub fn delete_target_tx(tx: &Connection, target_kind: &str, target_id: &str) -> Result<()> {
    // Collect IDs first for the same reason as `list`: a corrupt payload must
    // not make `json_extract` abort the audio/practice deletion transaction.
    let mut statement = tx.prepare("SELECT id, payload FROM ai_records WHERE kind = ?1")?;
    let rows = statement.query_map(params![KIND], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut ids = Vec::new();
    for row in rows {
        let (id, payload) = row?;
        if target_of(&payload)
            .is_some_and(|(kind, target)| kind == target_kind && target == target_id)
        {
            ids.push(id);
        }
    }
    for id in ids {
        tx.execute(
            "DELETE FROM ai_records WHERE id = ?1 AND kind = ?2",
            params![id, KIND],
        )?;
    }
    Ok(())
}

pub fn delete_target(lib: &Library, target_kind: &str, target_id: &str) -> Result<()> {
    let mut db = lib.db()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    delete_target_tx(&tx, target_kind, target_id)?;
    tx.commit()?;
    Ok(())
}

/// Backup restore remaps audio IDs on name collisions; rewrite the target ID.
pub fn map_audio(row: &mut Row, mapping: &HashMap<(String, String), String>) -> Result<()> {
    if text(row, "kind") != KIND {
        return Ok(());
    }
    let mut annotation: Annotation = match serde_json::from_str(&text(row, "payload")) {
        Ok(annotation) => annotation,
        Err(error) => {
            // Leave the payload untouched instead of failing the whole restore.
            eprintln!("跳过损坏的批注记录：{error:#}");
            return Ok(());
        }
    };
    if let Some(mapped) =
        mapping.get(&(annotation.target_kind.clone(), annotation.target_id.clone()))
    {
        annotation.target_id = mapped.clone();
        row.insert("payload".into(), json!(serde_json::to_string(&annotation)?));
    }
    Ok(())
}

/// Treat the same cue and same phrase as one annotation so creating twice
/// updates smoothly instead of stacking duplicate underlines.
pub fn duplicate<'a>(annotations: &'a [Annotation], anchor: &Anchor) -> Option<&'a Annotation> {
    let quote = folded(&anchor.quote);
    annotations.iter().find(|a| {
        (a.start - anchor.start).abs() <= 0.75
            && (a.end - anchor.end).abs() <= 0.75
            && folded(&a.quote) == quote
    })
}

/// Map annotations onto rendered cues as character ranges of the cue original.
/// Matching first trusts nearby timestamps, then falls back to the quoted text.
pub fn placements(
    annotations: &[Annotation],
    cues: &[Cue],
) -> BTreeMap<usize, Vec<(Range<usize>, usize)>> {
    let mut placed = BTreeMap::new();
    for (index, annotation) in annotations.iter().enumerate() {
        let Some(cue_index) = cue_index(annotation, cues) else {
            continue;
        };
        let cue_text = cue_original(&cues[cue_index]);
        let Some(range) = quote_char_range(&cue_text, &annotation.quote) else {
            continue;
        };
        placed
            .entry(cue_index)
            .or_insert_with(Vec::new)
            .push((range, index));
    }
    placed
}

/// Locate the cue an annotation belongs to after a re-transcription.
pub fn cue_index(annotation: &Annotation, cues: &[Cue]) -> Option<usize> {
    let close = |cue: &Cue| {
        (cue.start - annotation.start).abs() <= 0.75 && (cue.end - annotation.end).abs() <= 0.75
    };
    let quote_at =
        |index: usize| quote_char_range(&cue_original(&cues[index]), &annotation.quote).is_some();
    if let Some(index) = cues.iter().position(close)
        && quote_at(index)
    {
        return Some(index);
    }
    // Text wins when a regenerated transcript moved the sentence far enough
    // that a neighbouring cue's timestamp happens to look closer.
    if let Some(index) = cues
        .iter()
        .position(|cue| quote_char_range(&cue_original(cue), &annotation.quote).is_some())
    {
        return Some(index);
    }
    if let Some(index) = cues.iter().position(close) {
        return Some(index);
    }
    // A regenerated transcript may split or merge a sentence; accept any cue
    // containing the annotated start time with a small tolerance.
    if let Some(index) = cues
        .iter()
        .position(|cue| annotation.start >= cue.start - 0.25 && annotation.start < cue.end + 0.25)
    {
        return Some(index);
    }
    let middle = (annotation.start + annotation.end) / 2.;
    cues.iter().position(|cue| {
        let center = (cue.start + cue.end) / 2.;
        (center - middle).abs() <= 1.0
    })
}

/// Original-language text of one cue.
pub fn cue_original(cue: &Cue) -> String {
    subtitles::languages(std::slice::from_ref(cue)).0
}

/// Character ranges of whitespace-separated words, aligned with `subtitles::words`.
pub fn word_char_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut chars_before = 0;
    let mut consumed = 0;
    for word in text.split_whitespace() {
        let Some(found) = text[consumed..].find(word) else {
            continue;
        };
        let byte_start = consumed + found;
        let start = chars_before + text[consumed..byte_start].chars().count();
        let len = word.chars().count();
        spans.push(start..start + len);
        chars_before = start + len;
        consumed = byte_start + word.len();
    }
    spans
}

/// Locate a saved quote inside the cue text. Tries an exact match, then a
/// case-insensitive, whitespace-collapsed comparison with punctuation intact.
pub fn quote_char_range(cue_text: &str, quote: &str) -> Option<Range<usize>> {
    let quote = quote.trim();
    if quote.is_empty() {
        return None;
    }
    if let Some(byte) = cue_text.find(quote) {
        let start = cue_text[..byte].chars().count();
        return Some(start..start + quote.chars().count());
    }
    let folded_quote = folded(quote);
    if folded_quote.is_empty() {
        return None;
    }
    let (folded_cue, origin) = folded_with_origin(cue_text);
    let position = folded_cue
        .windows(folded_quote.len())
        .position(|window| window == folded_quote.as_slice())?;
    let start = origin[position];
    let end = origin[position + folded_quote.len() - 1] + 1;
    Some(start..end)
}

fn folded(text: &str) -> Vec<char> {
    folded_with_origin(text).0
}

fn folded_with_origin(text: &str) -> (Vec<char>, Vec<usize>) {
    let mut folded = Vec::new();
    let mut origin = Vec::new();
    for (index, ch) in text.chars().enumerate() {
        if ch.is_whitespace() {
            if folded.last() == Some(&' ') {
                continue;
            }
            folded.push(' ');
            origin.push(index);
        } else {
            folded.push(ch.to_lowercase().next().unwrap_or(ch));
            origin.push(index);
        }
    }
    (folded, origin)
}

/// `[mm:ss]` timeline label used by the note panel and Markdown export.
pub fn clock(seconds: f64) -> String {
    let total = seconds.max(0.).round() as u64;
    format!("{:02}:{:02}", total / 60, total % 60)
}

/// Format the freeform summary plus timeline annotations for the clipboard.
pub fn markdown(summary: &str, annotations: &[Annotation], ui: UiLang) -> String {
    let mut out = String::new();
    match ui {
        UiLang::Zh => {
            out.push_str("# 音频笔记\n\n");
            out.push_str(if summary.trim().is_empty() {
                "（暂无总结）"
            } else {
                summary.trim()
            });
            out.push_str("\n\n## 时间轴批注\n\n");
            if annotations.is_empty() {
                out.push_str("（暂无批注）\n");
            }
        }
        UiLang::Es => {
            out.push_str("# Notas de audio\n\n");
            out.push_str(if summary.trim().is_empty() {
                "(Sin resumen)"
            } else {
                summary.trim()
            });
            out.push_str("\n\n## Notas de la línea de tiempo\n\n");
            if annotations.is_empty() {
                out.push_str("(Sin notas)\n");
            }
        }
    }
    for annotation in annotations {
        let note = annotation.note.trim().replace('\n', " ");
        out.push_str(&format!(
            "- [{}] **{}** — {}\n",
            clock(annotation.start),
            annotation.quote.trim(),
            note
        ));
    }
    out
}

/// Create a sentence card from the annotated original sentence (or phrase)
/// and its note. Reuses the existing sentence-card store.
pub fn to_flashcard(lib: &Library, annotation: &Annotation) -> Result<String> {
    let front = if annotation.cue_text.trim().is_empty() {
        annotation.quote.trim()
    } else {
        annotation.cue_text.trim()
    };
    ensure!(!front.is_empty(), "批注没有可写入闪卡的原句");
    let back = if annotation.cue_text.contains(annotation.quote.trim())
        || annotation.quote.trim().is_empty()
    {
        annotation.note.trim().to_string()
    } else {
        format!("{}\n\n{}", annotation.quote.trim(), annotation.note.trim())
    };
    documents::save_sentence(lib, front, &back)
}
