use super::{Card, CardKind, Library, column_text, study_day, text};
use crate::{annotations, clip_marks};
use anyhow::{Context, Result, ensure};
use chrono::{Local, Utc};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
};

/// Preview of the actual next interval for each grade button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GradePreview {
    pub again: String,
    pub hard: String,
    pub good: String,
}

impl GradePreview {
    pub fn label(&self, grade: &str) -> &str {
        match grade {
            "again" => &self.again,
            "hard" => &self.hard,
            _ => &self.good,
        }
    }
}

/// Exact pre-grade database state for a short-lived undo.
#[derive(Clone, Debug)]
pub struct GradeUndo {
    pub kind: String,
    pub id: String,
    previous_schedule: Option<ScheduleSnapshot>,
    after_schedule: ScheduleSnapshot,
    day: String,
    previous_next_kind: Option<String>,
    after_next_kind: Option<String>,
    changed_next_kind: bool,
    pub undone: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct ScheduleSnapshot {
    ease: f64,
    interval_days: f64,
    due_at: String,
    reps: f64,
    lapses: f64,
    suspended: i64,
    last_graded_at: Option<String>,
    created_at: String,
}

fn schedule_snapshot(
    db: &Transaction<'_>,
    kind: &str,
    id: &str,
) -> Result<Option<ScheduleSnapshot>> {
    Ok(db
        .query_row(
            "SELECT ease,interval_days,due_at,reps,lapses,suspended,last_graded_at,created_at FROM review_schedule WHERE card_kind=? AND card_id=?",
            params![kind, id],
            |row| {
                Ok(ScheduleSnapshot {
                    ease: row.get(0)?,
                    interval_days: row.get(1)?,
                    due_at: row.get(2)?,
                    reps: row.get(3)?,
                    lapses: row.get(4)?,
                    suspended: row.get(5)?,
                    last_graded_at: row.get(6)?,
                    created_at: row.get(7)?,
                })
            },
        )
        .optional()?)
}

fn next_schedule(
    reps: f64,
    ease: f64,
    interval: f64,
    lapses: f64,
    grade: &str,
) -> Result<(f64, f64, f64)> {
    ensure!(["again", "hard", "good"].contains(&grade), "评分无效");
    let (next_ease, days, next_lapses) = if grade == "again" {
        (
            if reps == 0. {
                2.5
            } else {
                (ease - 0.2).max(1.3)
            },
            10. / 1440.,
            if reps > 0. { lapses + 1. } else { lapses },
        )
    } else if reps == 0. {
        (2.5, if grade == "good" { 4. } else { 1. }, lapses)
    } else if grade == "hard" {
        (
            (ease - 0.15).max(1.3),
            (interval * 1.2).clamp(1., 730.),
            lapses,
        )
    } else {
        (
            (ease + 0.1).min(3.2),
            (interval * ease).clamp(1., 730.),
            lapses,
        )
    };
    Ok((next_ease, days, next_lapses))
}

fn format_interval(days: f64) -> String {
    if days <= 0. {
        return "现在".into();
    }
    if days < 1. {
        let minutes = (days * 1440.).round().max(1.) as u64;
        if minutes < 60 {
            format!("{minutes} 分钟")
        } else {
            format!("{} 小时", minutes / 60)
        }
    } else if days < 30. {
        let rounded = (days * 10.).round() / 10.;
        if (rounded - rounded.round()).abs() < 0.05 {
            format!("{} 天", rounded.round() as u64)
        } else {
            format!("{rounded:.1} 天")
        }
    } else if days < 365. {
        format!("{:.1} 月", days / 30.)
    } else {
        format!("{:.1} 年", days / 365.)
    }
}

impl Library {
    pub fn grade_preview(&self, card: &Card) -> Result<GradePreview> {
        let db = self.db()?;
        let (reps, ease, interval, lapses) = db
            .query_row(
                "SELECT reps,ease,interval_days,lapses FROM review_schedule WHERE card_kind=? AND card_id=?",
                params![card.kind, card.id],
                |row| {
                    Ok((
                        row.get::<_, f64>(0)?,
                        row.get::<_, f64>(1)?,
                        row.get::<_, f64>(2)?,
                        row.get::<_, f64>(3)?,
                    ))
                },
            )
            .optional()?
            .unwrap_or((0., 2.5, 0., 0.));
        let again = format_interval(next_schedule(reps, ease, interval, lapses, "again")?.1);
        let hard = format_interval(next_schedule(reps, ease, interval, lapses, "hard")?.1);
        let good = format_interval(next_schedule(reps, ease, interval, lapses, "good")?.1);
        Ok(GradePreview { again, hard, good })
    }

    pub fn cards(&self, due: bool) -> Result<Vec<Card>> {
        self.cards_for_kind(due, "all")
    }
    pub fn cards_for_kind(&self, due: bool, kind: &str) -> Result<Vec<Card>> {
        let selected = if kind == "all" {
            None
        } else {
            Some(CardKind::from_name(kind).context("未知卡片类型")?)
        };
        let db = self.db()?;
        let mut cards = vec![];
        for card_kind in CardKind::ALL {
            if selected.is_some_and(|kind| kind != card_kind) {
                continue;
            }
            let spec = card_kind.table();
            let table = spec.name;
            let (front, back) = card_kind.text_fields();
            let media = spec.media.first().copied().unwrap_or("NULL");
            let timing = if card_kind == CardKind::Clip {
                "start_ms,end_ms"
            } else {
                "NULL,NULL"
            };
            let mut query = db.prepare(&format!(
                "SELECT id,{front},{back},{media},{timing} FROM {table} ORDER BY created_at,id"
            ))?;
            for card in query.query_map([], |row| {
                Ok(Card {
                    kind: card_kind.as_str().into(),
                    id: column_text(row, 0)?,
                    front: column_text(row, 1)?,
                    back: column_text(row, 2)?,
                    media: column_text(row, 3)?,
                    start: row
                        .get::<_, f64>(4)
                        .ok()
                        .filter(|n| n.is_finite())
                        .unwrap_or_default()
                        / 1000.,
                    end: row
                        .get::<_, f64>(5)
                        .ok()
                        .filter(|n| n.is_finite())
                        .unwrap_or_default()
                        / 1000.,
                })
            })? {
                cards.push(card?);
            }
        }
        if !due {
            return Ok(cards);
        }
        let schedules = self
            .list("review_schedule")?
            .into_iter()
            .map(|schedule| {
                (
                    (text(&schedule, "card_kind"), text(&schedule, "card_id")),
                    schedule,
                )
            })
            .collect::<BTreeMap<_, _>>();
        let now = Utc::now();
        let limit = self
            .setting("new_cards_per_day")?
            .parse::<usize>()
            .unwrap_or(20);
        let introduced: usize = self.db()?.query_row(
            "SELECT COUNT(*) FROM review_schedule WHERE reps>0 AND date(created_at,'localtime','-4 hours')=date('now','localtime','-4 hours')",
            [],
            |row| row.get(0),
        )?;
        let mut remaining = limit.saturating_sub(introduced);
        let mut scheduled = vec![];
        let mut new_cards: [VecDeque<Card>; CardKind::ALL.len()] =
            std::array::from_fn(|_| VecDeque::new());
        for card in cards {
            if let Some(schedule) = schedules.get(&(card.kind.clone(), card.id.clone())) {
                if schedule["suspended"].as_i64() != Some(0) {
                    continue;
                }
                if schedule["reps"].as_i64().unwrap_or(0) > 0 {
                    let due_at = text(schedule, "due_at");
                    if let Some(due_at) = super::review_time(&due_at)
                        && due_at <= now
                    {
                        scheduled.push((due_at, card));
                    }
                    continue;
                }
            }
            // A schedule created only by suspend/resume is still an unintroduced card.
            let index = CardKind::ALL
                .iter()
                .position(|kind| kind.as_str() == card.kind)
                .unwrap();
            new_cards[index].push_back(card);
        }
        scheduled.sort_by(|(a_due, a), (b_due, b)| {
            (a_due, &a.kind, &a.id).cmp(&(b_due, &b.kind, &b.id))
        });
        let mut cards = scheduled
            .into_iter()
            .map(|(_, card)| card)
            .collect::<Vec<_>>();
        let next_kind = self.setting("review_new_card_next_kind")?;
        let start = CardKind::ALL
            .iter()
            .position(|kind| kind.as_str() == next_kind)
            .unwrap_or(0);
        while remaining > 0 {
            let mut added = false;
            for offset in 0..CardKind::ALL.len() {
                if remaining == 0 {
                    break;
                }
                if let Some(card) = new_cards[(start + offset) % CardKind::ALL.len()].pop_front() {
                    cards.push(card);
                    remaining -= 1;
                    added = true;
                }
            }
            if !added {
                break;
            }
        }
        Ok(cards)
    }
    pub fn update_card(&self, card: &Card, front: &str, back: &str) -> Result<()> {
        ensure!(!front.trim().is_empty(), "原文不能为空");
        let kind = CardKind::from_name(&card.kind).context("未知卡片类型")?;
        let table = kind.table().name;
        let (a, b) = kind.text_fields();
        let count = self.db()?.execute(
            &format!("UPDATE {table} SET {a}=?,{b}=? WHERE id=?"),
            params![front.trim(), back.trim(), card.id],
        )?;
        ensure!(count == 1, "卡片尚未保存，请先收藏后编辑");
        Ok(())
    }
    /// Delete one flashcard and every record that exists only because of it.
    /// Favorites, schedule, provenance, notes and card-scoped annotations are
    /// removed in one IMMEDIATE transaction; annotations on the original audio
    /// or video are never touched. An exported clip file is pruned after commit
    /// once no table references it any more.
    pub fn delete_card(&self, card: &Card) -> Result<()> {
        let kind = CardKind::from_name(&card.kind).context("未知卡片类型")?;
        let table = kind.table().name;
        let key = format!("{}:{}", card.kind, card.id);
        let clip_file = matches!(kind, CardKind::Clip | CardKind::Video)
            .then(|| PathBuf::from(&card.media))
            .filter(|path| !path.as_os_str().is_empty());
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(&format!("DELETE FROM {table} WHERE id=?"), [&card.id])?;
        tx.execute("DELETE FROM discover_favorites WHERE key=?", [&key])?;
        if matches!(kind, CardKind::Clip | CardKind::Video) {
            tx.execute(
                "DELETE FROM ai_records WHERE id=? AND kind='clip_origin'",
                [format!("clip-origin:{}:{}", card.kind, card.id)],
            )?;
        }
        tx.execute(
            "DELETE FROM review_schedule WHERE card_kind=? AND card_id=?",
            params![card.kind, card.id],
        )?;
        tx.execute(
            "DELETE FROM ai_records WHERE id=? AND kind=?",
            params![
                format!("card-note:{}:{}", card.kind, card.id),
                annotations::CARD_NOTE_KIND
            ],
        )?;
        annotations::delete_target_tx(
            &tx,
            annotations::CARD,
            &annotations::card_target_id(&card.kind, &card.id),
        )?;
        tx.commit()?;
        if let Some(path) = clip_file
            && let Err(error) = clip_marks::prune_clip_media(self, &path)
        {
            // The database deletion already committed; keep the UI honest and
            // leave the stale file for the normal media cleanup view.
            eprintln!("无法清理已删除闪卡的切片文件：{error:#}");
        }
        Ok(())
    }
    pub fn grade(&self, card: &Card, grade: &str) -> Result<String> {
        self.grade_undoable(card, grade).map(|(due, _)| due)
    }

    /// Grade a card and return everything needed to undo the write atomically.
    pub fn grade_undoable(&self, card: &Card, grade: &str) -> Result<(String, GradeUndo)> {
        ensure!(["again", "hard", "good"].contains(&grade), "评分无效");
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let previous_schedule = schedule_snapshot(&tx, &card.kind, &card.id)?;
        let (reps, ease, interval, lapses) = previous_schedule
            .as_ref()
            .map(|s| (s.reps, s.ease, s.interval_days, s.lapses))
            .unwrap_or((0., 2.5, 0., 0.));
        let (next_ease, days, next_lapses) = next_schedule(reps, ease, interval, lapses, grade)?;
        let graded_at = Utc::now();
        let due = (graded_at + chrono::Duration::seconds((days * 86400.) as i64))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let timestamp = graded_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let day = study_day(graded_at.with_timezone(&Local));
        let previous_next_kind = tx
            .query_row(
                "SELECT value FROM app_settings WHERE key='review_new_card_next_kind'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        tx.execute("INSERT INTO review_schedule(card_kind,card_id,ease,interval_days,due_at,reps,lapses,last_graded_at,created_at) VALUES(?,?,?,?,?,?,?,?,?) ON CONFLICT(card_kind,card_id) DO UPDATE SET ease=excluded.ease,interval_days=excluded.interval_days,due_at=excluded.due_at,reps=excluded.reps,lapses=excluded.lapses,last_graded_at=excluded.last_graded_at,created_at=CASE WHEN review_schedule.reps=0 THEN excluded.created_at ELSE review_schedule.created_at END",params![card.kind,card.id,next_ease,days,due,reps+1.,next_lapses,timestamp,timestamp])?;
        tx.execute("INSERT INTO study_stats(day,review_count) VALUES(?,1) ON CONFLICT(day) DO UPDATE SET review_count=review_count+1",[day.as_str()])?;
        if reps == 0.
            && let Some(index) = CardKind::ALL
                .iter()
                .position(|kind| kind.as_str() == card.kind)
        {
            tx.execute("INSERT INTO app_settings(key,value) VALUES('review_new_card_next_kind',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[CardKind::ALL[(index + 1) % CardKind::ALL.len()].as_str()])?;
        }
        let after_schedule =
            schedule_snapshot(&tx, &card.kind, &card.id)?.context("评分后未找到复习计划")?;
        let after_next_kind = tx
            .query_row(
                "SELECT value FROM app_settings WHERE key='review_new_card_next_kind'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        tx.commit()?;
        Ok((
            due,
            GradeUndo {
                kind: card.kind.clone(),
                id: card.id.clone(),
                previous_schedule,
                after_schedule,
                day,
                previous_next_kind,
                after_next_kind,
                changed_next_kind: reps == 0.,
                undone: false,
            },
        ))
    }

    /// Undo exactly one grade. The schedule row must still equal the row this
    /// grade wrote, so another grade/sync cannot be overwritten and a second
    /// undo is rejected. Only this grade's review_count increment is removed;
    /// listening/pomodoro columns and other same-day reviews are preserved.
    /// The next-kind preference is restored only when this grade changed it
    /// and no other write has changed it since.
    pub fn undo_grade(&self, undo: &mut GradeUndo) -> Result<()> {
        ensure!(!undo.undone, "该评分已撤销");
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current =
            schedule_snapshot(&tx, &undo.kind, &undo.id)?.context("评分记录已被修改，无法撤销")?;
        ensure!(current == undo.after_schedule, "评分记录已被修改，无法撤销");
        tx.execute(
            "DELETE FROM review_schedule WHERE card_kind=? AND card_id=?",
            params![undo.kind, undo.id],
        )?;
        if let Some(s) = &undo.previous_schedule {
            tx.execute(
                "INSERT INTO review_schedule(card_kind,card_id,ease,interval_days,due_at,reps,lapses,suspended,last_graded_at,created_at) VALUES(?,?,?,?,?,?,?,?,?,?)",
                params![
                    undo.kind,
                    undo.id,
                    s.ease,
                    s.interval_days,
                    s.due_at,
                    s.reps,
                    s.lapses,
                    s.suspended,
                    s.last_graded_at,
                    s.created_at
                ],
            )?;
        }
        let changed = tx.execute(
            "UPDATE study_stats SET review_count=max(review_count-1,0) WHERE day=? AND review_count>0",
            [undo.day.as_str()],
        )?;
        ensure!(changed == 1, "统计已变化，无法撤销本次评分");
        tx.execute(
            "DELETE FROM study_stats WHERE day=? AND review_count=0 AND listen_seconds=0 AND pomodoro_count=0",
            [undo.day.as_str()],
        )?;
        if undo.changed_next_kind {
            let current_next = tx
                .query_row(
                    "SELECT value FROM app_settings WHERE key='review_new_card_next_kind'",
                    [],
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            if current_next == undo.after_next_kind {
                match &undo.previous_next_kind {
                    Some(value) => {
                        tx.execute(
                            "INSERT INTO app_settings(key,value) VALUES('review_new_card_next_kind',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                            [value.as_str()],
                        )?;
                    }
                    None => {
                        tx.execute(
                            "DELETE FROM app_settings WHERE key='review_new_card_next_kind'",
                            [],
                        )?;
                    }
                }
            }
        }
        tx.commit()?;
        undo.undone = true;
        Ok(())
    }
}
