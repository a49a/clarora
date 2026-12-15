//! Media-agnostic timestamped annotations anchored to subtitle text.
//!
//! Stored in `ai_records(kind = 'media_annotations')` with zero schema
//! migration. Rows carry `target_kind`/`target_id` so one model serves audio,
//! video instances and snippet cards. Clip cards resolve back to their source
//! media, which lets both surfaces edit the same rows. Restoring a backup into
//! a library that already owns a same-named audio remaps audio IDs;
//! [`map_audio`] keeps annotations attached during that merge.
use crate::{
    data::{Library, Row, now, text},
    documents,
    subtitles::{self, Cue},
    ui_language::UiLang,
    video_library, video_model,
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    path::{Path, PathBuf},
};

pub const KIND: &str = "media_annotations";
pub const AUDIO: &str = "audio";
/// Video annotations anchor to the concrete MediaInstance, matching the typed
/// video graph rather than a mutable file path.
pub const VIDEO: &str = "video";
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

/// Where the phrase annotations shown on one flashcard are stored.
#[derive(Clone, Debug, PartialEq)]
pub enum CardAnnotationTarget {
    /// The card still points at a live source audio/video, so its annotations
    /// are shared with that media instead of living only on the card.
    LinkedMedia {
        target_kind: String,
        target_id: String,
        start: f64,
        end: f64,
    },
    /// Hand-made cards, legacy clip cards without provenance, and cards whose
    /// source media was removed keep their own card-scoped annotations.
    CardOnly { target_id: String },
}

fn live_card_kind(origin: &crate::clip_marks::Origin) -> Option<&'static str> {
    match origin.source.page.as_str() {
        "listening" => Some("clip"),
        "video" => Some("video"),
        _ => None,
    }
}

/// Stored instance wins, then the legacy Origin field.
fn video_instance_of(origin: &crate::clip_marks::Origin) -> Option<String> {
    origin
        .source
        .instance_id
        .clone()
        .or(origin.instance_id.clone())
        .filter(|instance| !instance.trim().is_empty())
}

fn audio_in_library(lib: &Library, audio_id: &str) -> Result<bool> {
    Ok(!lib
        .rows(
            "SELECT id FROM listening_audios WHERE id=?",
            &[audio_id.to_string().into()],
        )?
        .is_empty())
}

fn video_in_library(lib: &Library, path: &Path) -> bool {
    video_library::Collection::load_read_only(lib)
        .ok()
        .is_some_and(|collection| collection.resolve_media_path(path).is_some())
}

/// Concrete local file behind one video flashcard's stored origin.
///
/// Series parts are resolved individually, so a card cut from P2 reopens P2
/// instead of the collection's current P1 file. The instance fallback keeps
/// older cards whose stored path no longer matches but whose MediaInstance is
/// still bound to a location.
pub fn resolve_card_video_source(
    lib: &Library,
    origin: &crate::clip_marks::Origin,
) -> Result<Option<(PathBuf, f64)>> {
    if origin.source.page != "video" {
        return Ok(None);
    }
    let collection = video_library::Collection::load_read_only(lib)?;
    let instance = video_instance_of(origin);
    Ok(collection
        .resolve_media_path_for(lib, Path::new(&origin.source.key), instance.as_deref())
        .map(|path| (path, origin.start)))
}

/// Resolve which annotation store backs this card, without writing anything.
pub fn resolve_card_target(
    lib: &Library,
    card_kind: &str,
    card_id: &str,
) -> Result<CardAnnotationTarget> {
    let card_only = || CardAnnotationTarget::CardOnly {
        target_id: card_target_id(card_kind, card_id),
    };
    let Some(origin) = crate::clip_marks::origin_for_card(lib, card_kind, card_id)? else {
        return Ok(card_only());
    };
    if !origin.start.is_finite() || !origin.end.is_finite() || origin.end < origin.start {
        return Ok(card_only());
    }
    match origin.source.page.as_str() {
        "listening" if audio_in_library(lib, &origin.source.key)? => {
            Ok(CardAnnotationTarget::LinkedMedia {
                target_kind: AUDIO.into(),
                target_id: origin.source.key,
                start: origin.start,
                end: origin.end,
            })
        }
        "video" => {
            let path = Path::new(&origin.source.key);
            let Some(instance) = video_instance_of(&origin)
                .or_else(|| video_model::instance_for_path(lib, path).ok().flatten())
            else {
                return Ok(card_only());
            };
            if video_in_library(lib, path) {
                Ok(CardAnnotationTarget::LinkedMedia {
                    target_kind: VIDEO.into(),
                    target_id: instance,
                    start: origin.start,
                    end: origin.end,
                })
            } else {
                Ok(card_only())
            }
        }
        _ => Ok(card_only()),
    }
}

fn window_overlaps(annotation: &Annotation, start: f64, end: f64) -> bool {
    annotation.end >= start - 0.5 && annotation.start <= end + 0.5
}

/// Every annotation shown on one flashcard plus where it is stored.
///
/// Linked cards read the source media's timeline and also merge older
/// card-scoped rows, so notes written before linking existed never disappear.
pub fn list_for_card(
    lib: &Library,
    card_kind: &str,
    card_id: &str,
) -> Result<(CardAnnotationTarget, Vec<Annotation>)> {
    let target = resolve_card_target(lib, card_kind, card_id)?;
    let mut annotations = match &target {
        CardAnnotationTarget::LinkedMedia {
            target_kind,
            target_id,
            start,
            end,
        } => {
            let mut merged = list(lib, target_kind, target_id)?
                .into_iter()
                .filter(|annotation| window_overlaps(annotation, *start, *end))
                .collect::<Vec<_>>();
            let legacy = list(lib, CARD, &card_target_id(card_kind, card_id))?;
            for annotation in legacy {
                if !merged.iter().any(|known| known.id == annotation.id) {
                    merged.push(annotation);
                }
            }
            merged
        }
        CardAnnotationTarget::CardOnly { target_id } => list(lib, CARD, target_id)?,
    };
    annotations.sort_by(|a, b| {
        a.start
            .total_cmp(&b.start)
            .then_with(|| a.created_at.cmp(&b.created_at))
    });
    Ok((target, annotations))
}

/// One surviving flashcard note shown beside its source media.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkedCardNote {
    pub card_kind: String,
    pub card_id: String,
    pub front: String,
    pub note: String,
    pub start: f64,
    pub end: f64,
}

fn origin_references(
    origin: &crate::clip_marks::Origin,
    target_kind: &str,
    target_id: &str,
    video_instance: Option<&str>,
) -> bool {
    match (origin.source.page.as_str(), target_kind) {
        ("listening", AUDIO) => origin.source.key == target_id,
        ("video", VIDEO) => video_instance == Some(target_id),
        _ => false,
    }
}

fn card_front(lib: &Library, card_kind: &str, card_id: &str) -> Result<Option<String>> {
    let table = match card_kind {
        "clip" => "clip_cards",
        "video" => "video_clips",
        _ => return Ok(None),
    };
    Ok(lib
        .rows(
            &format!("SELECT en_text FROM {table} WHERE id=?"),
            &[card_id.to_string().into()],
        )?
        .first()
        .map(|row| text(row, "en_text")))
}

/// Non-empty whole-card notes of the surviving cards cut from one media, in
/// timeline order. Used by media note panels and Markdown export.
pub fn linked_card_notes(
    lib: &Library,
    target_kind: &str,
    target_id: &str,
) -> Result<Vec<LinkedCardNote>> {
    let rows = lib.rows(
        "SELECT id, payload FROM ai_records WHERE kind='clip_origin'",
        &[],
    )?;
    let mut notes = Vec::new();
    for row in &rows {
        let payload = text(row, "payload");
        let origin: crate::clip_marks::Origin = match serde_json::from_str(&payload) {
            Ok(origin) => origin,
            Err(error) => {
                eprintln!("跳过损坏的片段来源记录：{error:#}");
                continue;
            }
        };
        let video_instance = (target_kind == VIDEO && origin.source.page == "video")
            .then(|| {
                video_instance_of(&origin).or_else(|| {
                    video_model::instance_for_path(lib, Path::new(&origin.source.key))
                        .ok()
                        .flatten()
                })
            })
            .flatten();
        if !origin_references(&origin, target_kind, target_id, video_instance.as_deref()) {
            continue;
        }
        let Some(card_kind) = live_card_kind(&origin) else {
            continue;
        };
        // The origin payload alone does not prove the card row still exists.
        let prefix = format!("clip-origin:{card_kind}:");
        let Some(card_id) = text(row, "id").strip_prefix(&prefix).map(str::to_owned) else {
            continue;
        };
        let note = load_card_note(lib, card_kind, &card_id)?;
        if note.trim().is_empty() {
            continue;
        }
        let front = card_front(lib, card_kind, &card_id)?.unwrap_or_default();
        notes.push(LinkedCardNote {
            card_kind: card_kind.into(),
            card_id,
            front,
            note,
            start: origin.start,
            end: origin.end,
        });
    }
    notes.sort_by(|a, b| {
        a.start
            .total_cmp(&b.start)
            .then_with(|| a.card_id.cmp(&b.card_id))
    });
    Ok(notes)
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

/// Hand annotations of media that is about to be deleted over to the surviving
/// flashcards cut from it, so deleting a source audio never erases notes the
/// user still sees on a card.
///
/// Each annotation overlapping a live card's `[start - 0.5, end + 0.5]` window
/// moves in place to the first matching card; further matching cards receive a
/// clone with a fresh ID so no card loses the note. Annotations matching no
/// live card stay on the media target and are removed by the subsequent
/// [`delete_target_tx`]. Returns the number of card copies written.
pub fn transfer_media_annotations_to_cards_tx(
    tx: &Connection,
    target_kind: &str,
    target_id: &str,
) -> Result<usize> {
    if target_id.trim().is_empty() {
        return Ok(0);
    }
    let origin_rows = crate::data::query_rows(
        tx,
        "SELECT id,payload FROM ai_records WHERE kind='clip_origin'",
        &[],
    )?;
    let mut cards: Vec<(String, String, f64, f64)> = Vec::new();
    for row in &origin_rows {
        let payload = text(row, "payload");
        let origin: crate::clip_marks::Origin = match serde_json::from_str(&payload) {
            Ok(origin) => origin,
            Err(error) => {
                eprintln!("跳过损坏的片段来源记录：{error:#}");
                continue;
            }
        };
        let video_instance = (target_kind == VIDEO && origin.source.page == "video")
            .then(|| {
                video_instance_of(&origin).or_else(|| {
                    video_model::instance_for_path_in(tx, Path::new(&origin.source.key))
                        .ok()
                        .flatten()
                })
            })
            .flatten();
        if !origin_references(&origin, target_kind, target_id, video_instance.as_deref())
            || !origin.start.is_finite()
            || !origin.end.is_finite()
            || origin.start < 0.
            || origin.end < origin.start
        {
            continue;
        }
        let Some(card_kind) = live_card_kind(&origin) else {
            continue;
        };
        let prefix = format!("clip-origin:{card_kind}:");
        let Some(card_id) = text(row, "id").strip_prefix(&prefix).map(str::to_owned) else {
            continue;
        };
        let table = if card_kind == "clip" {
            "clip_cards"
        } else {
            "video_clips"
        };
        let alive: i64 = tx.query_row(
            &format!("SELECT count(*) FROM {table} WHERE id=?"),
            [&card_id],
            |row| row.get(0),
        )?;
        if alive == 0 {
            continue;
        }
        cards.push((card_kind.into(), card_id, origin.start, origin.end));
    }
    if cards.is_empty() {
        return Ok(0);
    }
    cards.sort_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.1.cmp(&b.1)));
    let rows = crate::data::query_rows(
        tx,
        "SELECT id, payload FROM ai_records WHERE kind = ?1",
        &[KIND.to_string().into()],
    )?;
    let mut moved = 0;
    for row in &rows {
        let payload = text(row, "payload");
        let Some((kind, id)) = target_of(&payload) else {
            continue;
        };
        if kind != target_kind || id != target_id {
            continue;
        }
        let annotation: Annotation = match serde_json::from_str(&payload) {
            Ok(annotation) => annotation,
            Err(error) => {
                eprintln!("跳过损坏的批注记录：{error:#}");
                continue;
            }
        };
        let matching = cards
            .iter()
            .filter(|(_, _, start, end)| window_overlaps(&annotation, *start, *end))
            .collect::<Vec<_>>();
        for (index, (card_kind, card_id, _, _)) in matching.iter().enumerate() {
            let mut copy = annotation.clone();
            copy.target_kind = CARD.into();
            copy.target_id = card_target_id(card_kind, card_id);
            if index > 0 {
                copy.id = crate::data::id();
                copy.created_at = now();
                copy.updated_at = copy.created_at.clone();
            }
            tx.execute(
                "INSERT INTO ai_records(id, kind, payload, created_at)
                 VALUES(?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET payload = excluded.payload",
                params![
                    record_id(&copy.id),
                    KIND,
                    serde_json::to_string(&copy)?,
                    copy.created_at
                ],
            )?;
            moved += 1;
        }
    }
    Ok(moved)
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
/// Phrases that span consecutive cues (common when Whisper splits one sentence
/// across two subtitle rows) place their underline across every covered cue.
pub fn placements(
    annotations: &[Annotation],
    cues: &[Cue],
) -> BTreeMap<usize, Vec<(Range<usize>, usize)>> {
    let mut placed = BTreeMap::new();
    for (index, annotation) in annotations.iter().enumerate() {
        let Some(cue_idx) = cue_index(annotation, cues) else {
            continue;
        };
        let cue_text = cue_original(&cues[cue_idx]);
        if let Some(range) = quote_char_range(&cue_text, &annotation.quote) {
            placed
                .entry(cue_idx)
                .or_insert_with(Vec::new)
                .push((range, index));
            continue;
        }
        // Fallback for cross-cue phrases spanning up to 4 consecutive cues.
        let window_start = cue_idx.saturating_sub(1);
        let window_end = (cue_idx + 4).min(cues.len());
        let mut joined = String::new();
        let mut spans: Vec<(usize, Range<usize>)> = Vec::new();
        let mut char_cursor = 0usize;
        for (offset, cue) in cues[window_start..window_end].iter().enumerate() {
            let orig = cue_original(cue);
            let orig_chars = orig.chars().count();
            if !joined.is_empty() {
                joined.push(' ');
                char_cursor += 1;
            }
            joined.push_str(&orig);
            spans.push((window_start + offset, char_cursor..char_cursor + orig_chars));
            char_cursor += orig_chars;
        }
        if let Some(matched) = quote_char_range(&joined, &annotation.quote) {
            for (c_idx, c_span) in spans {
                let start = matched.start.max(c_span.start);
                let end = matched.end.min(c_span.end);
                if start < end {
                    placed
                        .entry(c_idx)
                        .or_insert_with(Vec::new)
                        .push((start - c_span.start..end - c_span.start, index));
                }
            }
        }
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

/// Byte ranges of whitespace-separated words, aligned with [`word_char_spans`].
pub fn word_byte_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut consumed = 0;
    for word in text.split_whitespace() {
        let Some(found) = text[consumed..].find(word) else {
            continue;
        };
        let start = consumed + found;
        let end = start + word.len();
        spans.push(start..end);
        consumed = end;
    }
    spans
}

/// Byte offset of one character index, always on a UTF-8 boundary.
fn byte_offset(text: &str, chars: usize) -> Option<usize> {
    if chars == text.chars().count() {
        return Some(text.len());
    }
    text.char_indices().nth(chars).map(|(byte, _)| byte)
}

/// Locate one saved quote inside arbitrary text and return its byte range.
/// The range always falls on UTF-8 character boundaries.
pub fn quote_byte_range(text: &str, quote: &str) -> Option<Range<usize>> {
    let chars = quote_char_range(text, quote)?;
    let start = byte_offset(text, chars.start)?;
    let end = byte_offset(text, chars.end)?;
    (start < end && text.is_char_boundary(start) && text.is_char_boundary(end))
        .then_some(start..end)
}

/// Byte ranges of every annotation quote that hits `text`, paired with the
/// annotation's index. Case- and whitespace-insensitive like the subtitle
/// matcher, sorted by start offset; overlapping phrases keep the first span so
/// one line never paints two stacked amber underlines.
pub fn quote_byte_spans(text: &str, annotations: &[Annotation]) -> Vec<(Range<usize>, usize)> {
    let mut spans = Vec::new();
    for (index, annotation) in annotations.iter().enumerate() {
        let Some(range) = quote_byte_range(text, &annotation.quote) else {
            continue;
        };
        spans.push((range, index));
    }
    spans.sort_by(|a, b| {
        a.0.start
            .cmp(&b.0.start)
            .then_with(|| b.0.end.cmp(&a.0.end))
    });
    let mut merged: Vec<(Range<usize>, usize)> = Vec::with_capacity(spans.len());
    for (range, index) in spans {
        if merged
            .last()
            .is_some_and(|(previous, _)| range.start < previous.end)
        {
            continue;
        }
        merged.push((range, index));
    }
    merged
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
    markdown_with_cards(summary, annotations, &[], ui)
}

/// Same export with the notes of surviving linked flashcards appended, so an
/// audio note document keeps the follow-up written on each cut-out card.
pub fn markdown_with_cards(
    summary: &str,
    annotations: &[Annotation],
    linked: &[LinkedCardNote],
    ui: UiLang,
) -> String {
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
    if !linked.is_empty() {
        let heading = match ui {
            UiLang::Zh => "## 关联闪卡笔记\n\n",
            UiLang::Es => "## Notas de tarjetas asociadas\n\n",
        };
        out.push_str(heading);
        for note in linked {
            out.push_str(&format!(
                "- [{}] **{}** — {}\n",
                clock(note.start),
                note.front.trim(),
                note.note.trim().replace('\n', " ")
            ));
        }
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
