//! Durable focus/pause intervals inside a focus round, and study-day views.
use crate::data::{self, Row, text};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Local, NaiveDate, Offset, TimeZone, Timelike};
use rusqlite::Connection;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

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

pub(crate) fn study_start(date: NaiveDate) -> Option<DateTime<Local>> {
    let wall = date.and_hms_opt(4, 0, 0)?;
    (0..=180).find_map(|minute| {
        let time = wall.checked_add_signed(chrono::Duration::minutes(minute))?;
        Local.from_local_datetime(&time).earliest()
    })
}

pub fn day_bounds(day: &str) -> Option<(u64, u64)> {
    let date = NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    let start = study_start(date)?;
    let end = study_start(date.succ_opt()?)?;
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

/// A maximal run of focus inside one study day. Overlapping or adjacent
/// segments (a gap of at most one second) are merged so a stretch that crosses
/// an hour boundary stays one block for both display and duration totals.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContinuousFocus {
    pub start_ms: u64,
    pub end_ms: u64,
    pub duration_ms: u64,
    pub ongoing: bool,
}

/// Merge overlapping or adjacent focus segments within one study day
/// (gap <= 1000ms) so a continuous focus stretch across an hour boundary is
/// never split into separate hourly pieces.
pub fn continuous_focus_blocks(
    segments: &[Segment],
    day: &str,
    now_ms: u64,
) -> Vec<ContinuousFocus> {
    let mut focus = segments
        .iter()
        .filter(|segment| segment.is_focus())
        .filter_map(|segment| clip_to_day(segment, day, now_ms))
        .map(|view| (view.start_ms, view.end_ms, view.ongoing))
        .collect::<Vec<_>>();
    focus.sort_unstable_by_key(|(start, end, _)| (*start, *end));
    let mut blocks: Vec<ContinuousFocus> = Vec::with_capacity(focus.len());
    for (start, end, ongoing) in focus {
        if let Some(block) = blocks.last_mut()
            && start <= block.end_ms.saturating_add(1_000)
        {
            block.end_ms = block.end_ms.max(end);
            block.duration_ms = block.end_ms - block.start_ms;
            block.ongoing |= ongoing;
        } else {
            blocks.push(ContinuousFocus {
                start_ms: start,
                end_ms: end,
                duration_ms: end - start,
                ongoing,
            });
        }
    }
    blocks
}

/// Continuous focus blocks that overlap the given hour. Each returned block is
/// the whole stretch, not a clipped hourly slice.
pub fn continuous_focus_in_hour(
    blocks: &[ContinuousFocus],
    hour_start_ms: u64,
    hour_end_ms: u64,
) -> Vec<&ContinuousFocus> {
    blocks
        .iter()
        .filter(|block| block.start_ms < hour_end_ms && block.end_ms > hour_start_ms)
        .collect()
}

pub const CLOCK_HOUR_MS: u64 = 3_600_000;

#[derive(Default)]
pub struct FocusHour {
    pub duration_ms: u64,
    pub elapsed_ms: u64,
    pub focus_ms: u64,
    /// Clock offsets for drawing. Both occurrences of a repeated minute share a position.
    pub elapsed_spans: Vec<Range<u64>>,
    pub focus_spans: Vec<Range<u64>>,
}

fn merge_spans(spans: &mut Vec<Range<u64>>) {
    spans.sort_unstable_by_key(|span| span.start);
    let mut merged = 0;
    for index in 0..spans.len() {
        let span = spans[index].clone();
        if merged > 0 && spans[merged - 1].end >= span.start {
            spans[merged - 1].end = spans[merged - 1].end.max(span.end);
        } else {
            spans[merged] = span;
            merged += 1;
        }
    }
    spans.truncate(merged);
}

impl FocusHour {
    fn add_portion(&mut self, start: u64, end: u64, offset: u64, now: u64, focus: &[Range<u64>]) {
        self.duration_ms += end - start;
        let observed = end.min(now);
        if observed <= start {
            return;
        }
        self.elapsed_ms += observed - start;
        self.elapsed_spans.push(offset..offset + observed - start);
        for span in focus.iter().take_while(|span| span.start < observed) {
            let from = span.start.max(start);
            let to = span.end.min(observed);
            if from < to {
                self.focus_ms += to - from;
                self.focus_spans
                    .push((offset + from - start)..(offset + to - start));
            }
        }
    }
}

fn local_time_at(ms: u64) -> Option<DateTime<Local>> {
    DateTime::from_timestamp_millis(i64::try_from(ms).ok()?).map(|time| time.with_timezone(&Local))
}

/// Walk a day with a UTC offset change in local-clock pieces. A repeated
/// hour can contain two pieces with the same clock offsets. Missing clock
/// minutes have no pieces, so they can never appear as recorded focus.
fn add_transition_hours(
    hours: &mut [FocusHour; 24],
    day: &str,
    start: u64,
    end: u64,
    now: u64,
    focus: &[Range<u64>],
) -> Option<()> {
    let day_clock = NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .ok()?
        .and_hms_opt(4, 0, 0)?;
    let mut at = start;
    while at < end {
        let local = local_time_at(at)?;
        let clock = local.naive_local();
        let offset =
            u64::from(local.minute()) * 60_000 + u64::from(local.second()) * 1_000 + at % 1_000;
        let mut limit = end.min(at + CLOCK_HOUR_MS - offset);
        let zone_offset = local.offset().fix();
        if local_time_at(limit - 1)?.offset().fix() != zone_offset {
            // Find the first instant with the new offset before the next wall hour.
            let (mut old, mut new) = (at, limit - 1);
            while new - old > 1 {
                let middle = old + (new - old) / 2;
                if local_time_at(middle)?.offset().fix() == zone_offset {
                    old = middle;
                } else {
                    new = middle;
                }
            }
            limit = new;
        }
        let local_hour = clock.with_minute(0)?.with_second(0)?.with_nanosecond(0)?;
        let column = (local_hour - day_clock).num_hours().rem_euclid(24) as usize;
        hours[column].add_portion(at, limit, offset, now, focus);
        at = limit;
    }
    Some(())
}

/// Use local clock minutes for the visual axis, and actual elapsed time for duration totals.
pub fn hourly_focus(segments: &[Segment], day: &str, now: u64) -> [FocusHour; 24] {
    let mut hours = std::array::from_fn(|_| FocusHour::default());
    let Some((start, end)) = day_bounds(day) else {
        return hours;
    };
    let mut focus = segments
        .iter()
        .filter(|segment| segment.is_focus())
        .filter_map(|segment| {
            let from = segment.started_ms.max(start);
            let to = segment.ended_ms.unwrap_or(now).min(end).min(now);
            (from < to).then_some(from..to)
        })
        .collect();
    merge_spans(&mut focus);
    if end - start == 24 * CLOCK_HOUR_MS {
        for (column, hour) in hours.iter_mut().enumerate() {
            let from = start + column as u64 * CLOCK_HOUR_MS;
            hour.add_portion(from, from + CLOCK_HOUR_MS, 0, now, &focus);
        }
    } else {
        let _ = add_transition_hours(&mut hours, day, start, end, now, &focus);
        for hour in &mut hours {
            merge_spans(&mut hour.elapsed_spans);
            merge_spans(&mut hour.focus_spans);
        }
    }
    hours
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
