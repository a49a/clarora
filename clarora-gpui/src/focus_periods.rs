//! Durable focus/pause intervals inside a focus round, and study-day views.
use crate::data::{self, Row, text};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone};
use rusqlite::Connection;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const FOCUS: &str = "focus";
pub const PAUSE: &str = "pause";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub id: String,
    pub round_id: String,
    pub kind: String,
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
    pub checkpoint_ms: u64,
}

impl Segment {
    pub fn from_row(row: &Row) -> Result<Self> {
        let kind = text(row, "kind");
        ensure!(kind == FOCUS || kind == PAUSE, "专注时段类型无效：{kind}");
        let started_ms = row
            .get("started_ms")
            .and_then(Value::as_u64)
            .context("专注时段缺少开始时间")?;
        let checkpoint_ms = row
            .get("checkpoint_ms")
            .and_then(Value::as_u64)
            .unwrap_or(started_ms)
            .max(started_ms);
        Ok(Self {
            id: text(row, "id"),
            round_id: text(row, "round_id"),
            kind,
            started_ms,
            ended_ms: row.get("ended_ms").and_then(Value::as_u64),
            checkpoint_ms,
        })
    }
    pub fn ongoing(&self) -> bool {
        self.ended_ms.is_none()
    }
    pub fn is_focus(&self) -> bool {
        self.kind == FOCUS
    }
}

/// Close every still-open focus interval at its last durable checkpoint after
/// an unexpected exit. A pause interval stays open because the timer itself is
/// still paused on reopen; pause time is never added to focus. This is
/// idempotent and never counts closed-app time as focus.
pub fn recover_open(db: &Connection) -> Result<usize> {
    Ok(db.execute(
        "UPDATE focus_segments
         SET ended_ms = CASE WHEN checkpoint_ms > started_ms THEN checkpoint_ms ELSE started_ms END
         WHERE ended_ms IS NULL AND kind = 'focus'",
        [],
    )?)
}

pub fn close_open(tx: &Connection, round_id: &str, ended_ms: u64) -> Result<()> {
    tx.execute(
        "UPDATE focus_segments
         SET ended_ms = CASE WHEN ?2 > started_ms THEN ?2 ELSE started_ms END,
             checkpoint_ms = CASE WHEN ?2 > checkpoint_ms THEN ?2 ELSE checkpoint_ms END
         WHERE round_id = ?1 AND ended_ms IS NULL",
        rusqlite::params![round_id, ended_ms],
    )?;
    Ok(())
}

pub fn checkpoint(tx: &Connection, round_id: &str, now: u64) -> Result<()> {
    tx.execute(
        "UPDATE focus_segments SET checkpoint_ms = CASE WHEN ?2 > checkpoint_ms THEN ?2 ELSE checkpoint_ms END
         WHERE round_id = ?1 AND ended_ms IS NULL",
        rusqlite::params![round_id, now],
    )?;
    Ok(())
}

/// Start a new focus or pause interval. An older open interval of the same
/// round is closed first, so transitions are idempotent even after a stale load.
pub fn open(tx: &Connection, round_id: &str, kind: &str, now: u64) -> Result<()> {
    ensure!(
        (kind == FOCUS || kind == PAUSE) && !round_id.is_empty(),
        "专注时段参数无效"
    );
    close_open(tx, round_id, now)?;
    tx.execute(
        "INSERT INTO focus_segments(id, round_id, kind, started_ms, ended_ms, checkpoint_ms)
         VALUES(?,?,?,?,NULL,?)",
        rusqlite::params![data::id(), round_id, kind, now, now],
    )?;
    Ok(())
}

/// Snapshot boundaries must not depend on the receiver's clock. An unfinished
/// focus/pause interval is sealed at its last checkpoint before export/import so
/// a restored library cannot count the gap until it reloads the timer, and a
/// target library's own timer is never touched.
pub fn seal_open_for_snapshot(data: &mut BTreeMap<String, Vec<Row>>) {
    let Some(rows) = data.get_mut("focus_segments") else {
        return;
    };
    for row in rows {
        if row.get("ended_ms").is_some_and(|value| !value.is_null()) {
            continue;
        }
        let started = row
            .get("started_ms")
            .and_then(Value::as_u64)
            .unwrap_or_default();
        let end = row
            .get("checkpoint_ms")
            .and_then(Value::as_u64)
            .unwrap_or(started)
            .max(started);
        row.insert("ended_ms".into(), Value::from(end));
        row.insert("checkpoint_ms".into(), Value::from(end));
    }
}

pub fn segments_for_round(db: &Connection, round_id: &str) -> Result<Vec<Segment>> {
    let mut statement = db.prepare(
        "SELECT id,round_id,kind,started_ms,ended_ms,checkpoint_ms
         FROM focus_segments WHERE round_id=? ORDER BY started_ms, rowid",
    )?;
    let rows = statement
        .query_map([round_id], |row| {
            Ok(Segment {
                id: row.get(0)?,
                round_id: row.get(1)?,
                kind: row.get(2)?,
                started_ms: row.get(3)?,
                ended_ms: row.get(4)?,
                checkpoint_ms: row.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Load and validate all segments. Malformed rows are ignored for display so a
/// damaged timer row cannot hide the rest of the day.
pub fn parse(rows: &[Row]) -> Vec<Segment> {
    rows.iter()
        .filter_map(|row| Segment::from_row(row).ok())
        .filter(|segment| !segment.round_id.is_empty())
        .collect()
}

pub fn day_bounds(day: &str) -> Option<(u64, u64)> {
    let date = NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    let start = Local
        .with_ymd_and_hms(date.year(), date.month(), date.day(), 4, 0, 0)
        .single()?;
    let next = date.succ_opt()?;
    let end = Local
        .with_ymd_and_hms(next.year(), next.month(), next.day(), 4, 0, 0)
        .single()?;
    Some((
        u64::try_from(start.timestamp_millis()).ok()?,
        u64::try_from(end.timestamp_millis()).ok()?,
    ))
}

pub fn study_day_of(ms: u64) -> Option<String> {
    let time = DateTime::from_timestamp_millis(i64::try_from(ms).ok()?)?;
    Some(data::study_day(time.with_timezone(&Local)))
}

#[derive(Clone, Debug)]
pub struct DaySegment {
    pub segment: Segment,
    pub start_ms: u64,
    pub end_ms: u64,
    pub ongoing: bool,
    pub clipped_start: bool,
    pub clipped_end: bool,
}

impl DaySegment {
    pub fn focus_ms(&self) -> u64 {
        if self.segment.is_focus() {
            self.end_ms.saturating_sub(self.start_ms)
        } else {
            0
        }
    }
    pub fn pause_ms(&self) -> u64 {
        if self.segment.is_focus() {
            0
        } else {
            self.end_ms.saturating_sub(self.start_ms)
        }
    }
}

/// Clip a segment into one study day. Running focus intervals use `now` for
/// display and totals; open intervals recovered after a crash are closed at the
/// checkpoint before this view is built. Pause time never contributes focus.
pub fn clip_to_day(segment: &Segment, day: &str, now: u64) -> Option<DaySegment> {
    let (day_start, day_end) = day_bounds(day)?;
    let started = segment.started_ms;
    let ended = segment.ended_ms.unwrap_or(now.max(started));
    if ended < started || started >= day_end || ended <= day_start {
        return None;
    }
    let start = started.max(day_start);
    let end = ended.min(day_end);
    if end <= start {
        return None;
    }
    Some(DaySegment {
        segment: segment.clone(),
        start_ms: start,
        end_ms: end,
        ongoing: segment.ongoing() && now < day_end,
        clipped_start: started < day_start,
        clipped_end: ended > day_end,
    })
}

/// Format a local time, prefixing the clock after midnight as "次日" relative to
/// the study-day date. 23:50 belongs to the study day; 00:20 and 03:50 are "次日".
pub fn display_time(ms: u64, day: &str) -> String {
    let Ok(ms) = i64::try_from(ms) else {
        return "--:--".into();
    };
    let Some(time) = DateTime::from_timestamp_millis(ms) else {
        return "--:--".into();
    };
    let local = time.with_timezone(&Local);
    let clock = local.format("%H:%M").to_string();
    let study_date = NaiveDate::parse_from_str(day, "%Y-%m-%d").ok();
    if study_date.is_some_and(|date| local.date_naive() > date) {
        format!("次日 {clock}")
    } else {
        clock
    }
}

/// Rounds written before focus_segments existed have only an end time and an
/// actual duration. Never fabricate a start or pause from those rows.
pub fn legacy_rounds_for_day(
    rows: &[Row],
    day: &str,
    segmented_rounds: &BTreeSet<String>,
) -> Vec<(String, u64, u64)> {
    let mut rounds = rows
        .iter()
        .filter_map(|row| {
            let id = text(row, "id");
            let ended = row.get("ended_ms").and_then(Value::as_u64)?;
            let actual = row.get("actual_ms").and_then(Value::as_u64)?;
            if segmented_rounds.contains(&id) || study_day_of(ended).as_deref() != Some(day) {
                return None;
            }
            Some((id, ended, actual))
        })
        .collect::<Vec<_>>();
    rounds.sort_by_key(|(_, ended, _)| *ended);
    rounds
}

pub fn format_duration(ms: u64) -> String {
    let minutes = ms as f64 / 60_000.;
    if ms < 60_000 {
        return format!("{} 秒", ms.div_ceil(1000));
    }
    if (minutes - minutes.round()).abs() < 0.05 {
        format!("{minutes:.0} 分钟")
    } else {
        format!("{minutes:.1} 分钟")
    }
}
