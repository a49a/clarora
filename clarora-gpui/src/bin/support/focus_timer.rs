//! Process restart, real SQLite and deterministic clock coverage for flexible focus.
use anyhow::{Context, Result, ensure};
use chrono::{Local, TimeZone};
use clarora_gpui::{
    backup,
    data::Library,
    focus_notes, focus_periods,
    focus_timer::{Event, KEY, Recommendation, Timer, Toggle},
};
use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};

const T: u64 = 1_800_000_000_000;
const MINUTE: u64 = 60_000;

fn local_ms(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> u64 {
    Local
        .with_ymd_and_hms(year, month, day, hour, minute, 0)
        .single()
        .expect("valid local time")
        .timestamp_millis() as u64
}

pub fn worker(root: &Path) -> Result<()> {
    let lib = Library::open(root.to_path_buf())?;
    let mut timer = Timer::load(&lib, T)?.timer;
    timer.toggle(&lib, T)?;
    timer.tick(&lib, T + 137_500)?;
    std::process::exit(0);
}

fn count(lib: &Library) -> Result<i64> {
    Ok(lib.db()?.query_row(
        "SELECT COALESCE(SUM(pomodoro_count),0) FROM study_stats",
        [],
        |r| r.get(0),
    )?)
}

pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let root = root.join("focus-timer");
    fs::create_dir_all(&root)?;
    let restart = root.join("restart");
    clarora_gpui::process::run(
        &std::env::current_exe()?,
        &[
            restart.to_string_lossy().into_owned(),
            "--focus-timer-worker".into(),
        ],
        &clarora_gpui::process::cancel_token(),
        Duration::from_secs(8),
    )?;
    let lib = Library::open(restart)?;
    let mut cases = vec![];
    let mut timer = Timer::load(&lib, T + 86_400_000)?.timer;
    ensure!(
        timer.paused()
            && timer.goal_seconds() == 1500
            && timer.display_seconds(T + 86_400_000) == 137,
        "process reopen counted offline time or lost checkpoint"
    );
    let restart_round = timer
        .round_id()
        .context("checkpoint lost round id")?
        .to_owned();
    let recovered = focus_periods::segments_for_round(&lib.db()?, &restart_round)?;
    ensure!(
        recovered.len() == 1
            && recovered[0].is_focus()
            && recovered[0].started_ms == T
            && recovered[0].ended_ms == Some(T + 137_500),
        "crash recovery did not close the open focus at its last checkpoint: {recovered:?}"
    );
    ensure!(
        focus_periods::segments_for_round(&lib.db()?, &restart_round)?
            .iter()
            .all(|segment| segment.ended_ms.is_some()),
        "crash recovery left an open segment that could absorb offline time"
    );
    ensure!(timer.toggle(&lib, T + 200_000)? == Toggle::Resumed);
    ensure!(timer.toggle(&lib, T + 202_750)? == Toggle::Paused);
    ensure!(
        Timer::load(&lib, T + 300_000)?
            .timer
            .display_seconds(T + 300_000)
            == 140
    );
    cases.push(json!(
        "process exit preserves checkpoint; paused time is excluded"
    ));

    let lib = Library::open(root.join("rounds"))?;
    let mut timer = Timer::load(&lib, T)?.timer;
    timer.set_goal(&lib, 45 * 60)?;
    timer.toggle(&lib, T)?;
    ensure!(
        timer.tick(&lib, T + 45 * MINUTE)? == Some(Event::GoalReached)
            && timer.is_running()
            && timer.focus()
            && count(&lib)? == 0,
        "minimum goal ended or prematurely counted the session"
    );
    ensure!(timer.tick(&lib, T + 47 * MINUTE)?.is_none());
    timer.record_distraction(&lib)?;
    let before = lib.setting(KEY)?;
    lib.db()?.execute_batch("CREATE TRIGGER reject_round BEFORE INSERT ON study_stats BEGIN SELECT RAISE(ABORT,'fixture write failure'); END;")?;
    ensure!(
        timer.finish(&lib, T + 50 * MINUTE).is_err()
            && lib.setting(KEY)? == before
            && timer.recent().is_empty()
    );
    lib.db()?.execute_batch("DROP TRIGGER reject_round")?;
    timer.finish(&lib, T + 50 * MINUTE)?;
    let continued = focus_periods::segments_for_round(&lib.db()?, &timer.recent()[0].id)?;
    ensure!(
        continued.len() == 1
            && continued[0].started_ms == T
            && continued[0].ended_ms == Some(T + 50 * MINUTE),
        "continuing after the goal split or lost the focus interval: {continued:?}"
    );
    let round = &timer.recent()[0];
    ensure!(
        round.actual_ms == 50 * MINUTE
            && round.goal_ms == 45 * MINUTE
            && round.distractions == 1
            && round.fatigue.is_none()
            && round.review_pending
            && count(&lib)? == 1
            && !timer.focus()
    );
    let id = round.id.clone();
    timer.review(&lib, &id, None)?;
    ensure!(!timer.recent()[0].review_pending && timer.recent()[0].fatigue.is_none());
    timer.review(&lib, &id, Some(1))?;
    let loaded = Timer::load(&lib, T + 56 * MINUTE)?;
    ensure!(
        loaded.completed == Some(Event::BreakEnded)
            && loaded.timer.awaiting_focus()
            && !loaded.timer.is_running()
            && loaded.timer.recent()[0].fatigue == Some(1)
            && loaded.timer.recent()[0].distractions == 1
            && count(&lib)? == 1
    );
    timer = loaded.timer;
    cases.push(json!(
        "goal fires once; explicit finish, optional review and break are durable and atomic"
    ));

    for n in 1..=2 {
        let start = T + n * 100 * MINUTE;
        timer.toggle(&lib, start)?;
        timer.finish(&lib, start + 50 * MINUTE)?;
        let id = timer.recent()[0].id.clone();
        ensure!(timer.recommendation() == Recommendation::NeedMore);
        timer.review(&lib, &id, Some(1))?;
        timer.tick(&lib, start + 55 * MINUTE)?;
    }
    ensure!(
        timer.recommendation() == Recommendation::IncreaseTo(3600) && timer.goal_seconds() == 2700
    );
    timer.set_goal(&lib, 3600)?;
    ensure!(timer.goal_seconds() == 3600 && timer.recommendation() == Recommendation::AtMaximum);
    timer.set_goal(&lib, 2700)?;
    let start = T + 500 * MINUTE;
    timer.toggle(&lib, start)?;
    timer.record_distraction(&lib)?;
    timer.record_distraction(&lib)?;
    timer.finish(&lib, start + 30 * MINUTE)?;
    let id = timer.recent()[0].id.clone();
    timer.review(&lib, &id, Some(3))?;
    ensure!(timer.recommendation() == Recommendation::Stay && count(&lib)? == 3);
    let rounds = serde_json::to_value(timer.recent())?;
    cases.push(json!("three comfortable rounds suggest 60 without changing the goal; early finish remains in the training history"));

    let mixed = Library::open(root.join("mixed-goals"))?;
    let mut timer = Timer::load(&mixed, T)?.timer;
    let mut start = T;
    for _ in 0..4 {
        for goal in [5, 20, 30] {
            timer.set_goal(&mixed, goal * 60)?;
            timer.toggle(&mixed, start)?;
            ensure!(timer.set_goal(&mixed, 3600).is_err(), "active goal changed");
            timer.finish(&mixed, start + goal * MINUTE)?;
            let id = timer.recent()[0].id.clone();
            ensure!(
                timer.recommendation() == Recommendation::NeedMore,
                "unrated session counted as low fatigue"
            );
            timer.review(&mixed, &id, Some(1))?;
            start += 100 * MINUTE;
            timer.tick(&mixed, start)?;
        }
    }
    for (goal, next) in [(5, 10), (20, 25), (30, 35)] {
        timer.set_goal(&mixed, goal * 60)?;
        timer = Timer::load(&mixed, start)?.timer;
        ensure!(
            timer.goal_seconds() == goal * 60
                && timer.recommendation() == Recommendation::IncreaseTo(next * 60),
            "mixed rounds lost the saved duration or used the wrong training sample"
        );
    }
    cases.push(json!(
        "mixed 5/20/30-minute targets persist and progress independently across reopen"
    ));

    let legacy = Library::open(root.join("legacy"))?;
    legacy.set_setting(KEY, &json!({"version":1,"strict":true,"focus":true,"paused":false,"duration_ms":1500000,"remaining_ms":1500000,"deadline_ms":T+10000}).to_string())?;
    let mut timer = Timer::load(&legacy, T)?.timer;
    ensure!(
        timer.paused()
            && !timer.strict()
            && timer.goal_seconds() == 1500
            && timer.display_seconds(T) == 1490
    );
    let mut stale = Timer::load(&legacy, T)?.timer;
    timer.resume_strict(&legacy, T)?;
    ensure!(stale.reset(&legacy).is_err());
    ensure!(timer.tick(&legacy, T + 10_000)? == Some(Event::GoalReached) && timer.strict());
    timer.interrupt(&legacy, T + 11_000, true)?;
    ensure!(timer.paused() && !timer.strict() && timer.distractions() == 1);
    for bad in ["not json", r#"{"version":999}"#] {
        legacy.set_setting(KEY, bad)?;
        let mut loaded = Timer::load(&legacy, T)?;
        ensure!(loaded.warning.is_some() && legacy.setting(KEY)? == bad);
        loaded.timer.reset(&legacy)?;
        ensure!(Timer::load(&legacy, T)?.warning.is_none());
    }
    cases.push(json!(
        "legacy countdown, strict interruption, concurrent writers and corrupt state recovery"
    ));

    let notes = Library::open(root.join("notes"))?;
    let mut timer = Timer::load(&notes, T)?.timer;
    timer.toggle(&notes, T)?;
    ensure!(
        focus_notes::save(&notes, "  ", T).is_err(),
        "blank note saved"
    );
    ensure!(
        focus_notes::save(&notes, &"长".repeat(focus_notes::MAX_CHARS + 1), T).is_err(),
        "oversized note saved"
    );
    let first = focus_notes::save(&notes, "  想到一个论文结构：先写结论  ", T + 1)?;
    ensure!(
        first.body == "想到一个论文结构：先写结论",
        "note whitespace not trimmed"
    );
    let second = focus_notes::save(&notes, "结束后查一下引用格式", T + 2)?;
    timer.record_distraction(&notes)?;
    timer.finish(&notes, T + 3 * MINUTE)?;
    let reopened = Library::open(notes.root.clone())?;
    let saved = focus_notes::list(&reopened, 10)?;
    ensure!(
        saved.len() == 2
            && saved[0].id == second.id
            && saved[1].body == "想到一个论文结构：先写结论"
            && saved[0].created_ms == T + 2
            && Timer::load(&reopened, T + 4 * MINUTE)?.timer.recent().len() == 1,
        "notes were lost or reordered after a finished round and reopen"
    );
    focus_notes::delete(&reopened, &saved[0].id)?;
    ensure!(
        focus_notes::list(&reopened, 10)?.len() == 1
            && focus_notes::delete(&reopened, &saved[0].id).is_err(),
        "note deletion was not durable or silently accepted a missing ID"
    );
    focus_notes::save(&reopened, "第三条", T + 5)?;
    ensure!(
        focus_notes::list(&reopened, 10)?.len() == 2,
        "new note after delete was not stored"
    );
    cases.push(json!(
        "focus notes survive finish and reopen; blank/oversized input rejected and deletion is durable"
    ));

    // Daily intervals: focus, pause and resumed focus stay in one round; a goal
    // milestone in the middle does not split the interval.
    let periods = Library::open(root.join("periods"))?;
    let start = local_ms(2026, 12, 4, 9, 10);
    let mut timer = Timer::load(&periods, start)?.timer;
    timer.set_goal(&periods, 25 * 60)?;
    timer.toggle(&periods, start)?;
    ensure!(timer.tick(&periods, start + 25 * MINUTE)? == Some(Event::GoalReached));
    ensure!(timer.toggle(&periods, start + 25 * MINUTE)? == Toggle::Paused);
    ensure!(timer.toggle(&periods, start + 33 * MINUTE)? == Toggle::Resumed);
    timer.finish(&periods, start + 56 * MINUTE)?;
    let round = timer.recent()[0].clone();
    ensure!(
        round.actual_ms == 48 * MINUTE,
        "example round actual duration"
    );
    let segments = focus_periods::parse(&periods.list("focus_segments")?);
    ensure!(
        segments.len() == 3
            && segments.iter().all(|segment| segment.round_id == round.id)
            && segments[0].is_focus()
            && segments[0].started_ms == start
            && segments[0].ended_ms == Some(start + 25 * MINUTE)
            && segments[1].kind == focus_periods::PAUSE
            && segments[1].started_ms == start + 25 * MINUTE
            && segments[1].ended_ms == Some(start + 33 * MINUTE)
            && segments[2].is_focus()
            && segments[2].started_ms == start + 33 * MINUTE
            && segments[2].ended_ms == Some(start + 56 * MINUTE),
        "focus/pause/focus intervals were not preserved in one round: {segments:?}"
    );
    let day = focus_periods::study_day_of(start).context("study day")?;
    let daily = segments
        .iter()
        .filter_map(|segment| focus_periods::clip_to_day(segment, &day, start + 60 * MINUTE))
        .collect::<Vec<_>>();
    let daily_focus: u64 = daily.iter().map(|segment| segment.focus_ms()).sum();
    let daily_pause: u64 = daily.iter().map(|segment| segment.pause_ms()).sum();
    ensure!(
        daily_focus == 48 * MINUTE && daily_pause == 8 * MINUTE,
        "daily totals must be 48 focus + 8 pause, got {daily_focus}/{daily_pause}"
    );
    ensure!(
        focus_periods::display_time(daily[0].start_ms, &day) == "09:10"
            && focus_periods::display_time(daily[0].end_ms, &day) == "09:35"
            && focus_periods::display_time(daily[1].start_ms, &day) == "09:35"
            && focus_periods::display_time(daily[1].end_ms, &day) == "09:43"
            && focus_periods::display_time(daily[2].start_ms, &day) == "09:43"
            && focus_periods::display_time(daily[2].end_ms, &day) == "10:06",
        "example clock labels are wrong: {:?}",
        daily
            .iter()
            .map(|segment| (
                focus_periods::display_time(segment.start_ms, &day),
                focus_periods::display_time(segment.end_ms, &day)
            ))
            .collect::<Vec<_>>()
    );
    ensure!(
        focus_periods::display_time(T + 56 * MINUTE, &day).contains(':'),
        "display time invalid"
    );
    let backup_zip = root.join("periods.zip");
    backup::export_local(&periods, &backup_zip)?;
    let restored = Library::open(root.join("periods-restored"))?;
    backup::import_local(&restored, &backup_zip)?;
    let restored_segments = focus_periods::parse(&restored.list("focus_segments")?);
    ensure!(
        restored_segments.len() == 3
            && restored_segments
                .iter()
                .all(|segment| segment.round_id == round.id)
            && restored.list("focus_sessions")?.len() == 1,
        "backup restore lost focus intervals or their round association"
    );
    let before_second_import = restored_segments.len();
    backup::import_local(&restored, &backup_zip)?;
    ensure!(
        focus_periods::parse(&restored.list("focus_segments")?).len() == before_second_import
            && restored.list("focus_sessions")?.len() == 1,
        "repeated restore duplicated focus time"
    );
    cases.push(json!(
        "focus/pause/focus intervals total 48 minutes in one round and survive backup without duplication"
    ));

    // An unfinished round is sealed at its last checkpoint before it enters a
    // backup. The archive must never make the receiver count time between the
    // checkpoint and its own current clock.
    let active = Library::open(root.join("active-backup"))?;
    let active_start = local_ms(2026, 12, 4, 14, 0);
    let mut active_timer = Timer::load(&active, active_start)?.timer;
    active_timer.toggle(&active, active_start)?;
    active_timer.tick(&active, active_start + MINUTE)?;
    let active_zip = root.join("active-round.zip");
    backup::export_local(&active, &active_zip)?;
    let active_restored = Library::open(root.join("active-restored"))?;
    backup::import_local(&active_restored, &active_zip)?;
    let active_segments = focus_periods::parse(&active_restored.list("focus_segments")?);
    ensure!(
        !active_segments.is_empty()
            && active_segments
                .iter()
                .all(|segment| segment.ended_ms.is_some())
            && active_segments
                .iter()
                .filter(|segment| segment.is_focus())
                .map(|segment| segment.ended_ms.unwrap_or(u64::MAX) - segment.started_ms)
                .sum::<u64>()
                == MINUTE,
        "unfinished round was not sealed at its checkpoint in backup: {active_segments:?}"
    );
    let active_day = focus_periods::study_day_of(active_start).context("active study day")?;
    let active_focus: u64 = active_segments
        .iter()
        .filter_map(|segment| {
            focus_periods::clip_to_day(segment, &active_day, active_start + 10 * MINUTE)
        })
        .map(|segment| segment.focus_ms())
        .sum();
    ensure!(
        active_focus == MINUTE,
        "unfinished backup counted more than its checkpoint: {active_focus}"
    );
    cases.push(json!(
        "unfinished round is sealed at checkpoint in backup and cannot inflate restored stats"
    ));
    // Import an in-progress archive first, then the same round's finalized
    // archive. The finalized segment must replace the shorter sealed one; the
    // round and segment totals must agree.
    active_timer.finish(&active, active_start + 2 * MINUTE)?;
    let finished_zip = root.join("active-finished.zip");
    backup::export_local(&active, &finished_zip)?;
    backup::import_local(&active_restored, &finished_zip)?;
    let merged_segments = focus_periods::parse(&active_restored.list("focus_segments")?);
    let merged_focus: u64 = merged_segments
        .iter()
        .filter(|segment| segment.is_focus())
        .map(|segment| segment.ended_ms.unwrap_or(u64::MAX) - segment.started_ms)
        .sum();
    let merged_rounds = active_restored.list("focus_sessions")?;
    ensure!(
        merged_focus == 2 * MINUTE
            && merged_rounds.len() == 1
            && merged_rounds[0]["actual_ms"].as_u64() == Some(2 * MINUTE),
        "finalized snapshot did not replace the earlier sealed segment: {merged_segments:?} {merged_rounds:?}"
    );
    // A later same-duration snapshot can add the fatigue review; it must merge
    // into the existing round instead of being skipped by equal durations.
    let round_id = active_timer.recent()[0].id.clone();
    active_timer.review(&active, &round_id, Some(2))?;
    let reviewed_zip = root.join("active-reviewed.zip");
    backup::export_local(&active, &reviewed_zip)?;
    backup::import_local(&active_restored, &reviewed_zip)?;
    let reviewed: (Option<i64>, i64) = active_restored.db()?.query_row(
        "SELECT fatigue,review_pending FROM focus_sessions WHERE id=?",
        [&round_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    ensure!(
        reviewed == (Some(2), 0),
        "later fatigue review was not merged into the existing round: {reviewed:?}"
    );
    cases.push(json!(
        "in-progress then finalized snapshot restores the longer segment and matching round"
    ));
    cases.push(json!(
        "same-duration finalized snapshot merges the later fatigue review"
    ));
    // Restoring the sealed archive into a library with its own active timer
    // must not replace the target timer state.
    let target = Library::open(root.join("active-target"))?;
    let target_start = local_ms(2026, 12, 4, 15, 0);
    let mut target_timer = Timer::load(&target, target_start)?.timer;
    target_timer.toggle(&target, target_start)?;
    target_timer.tick(&target, target_start + 2 * MINUTE)?;
    let target_saved = target.setting(KEY)?;
    backup::import_local(&target, &active_zip)?;
    ensure!(
        target.setting(KEY)? == target_saved,
        "restoring an archive replaced the target library's own timer state"
    );
    cases.push(json!(
        "restoring a sealed archive leaves the target library's active timer untouched"
    ));

    // 23:50–00:20 belongs to the original study day and is labelled 次日.
    let midnight = Library::open(root.join("midnight"))?;
    let late = local_ms(2026, 12, 1, 23, 50);
    let mut timer = Timer::load(&midnight, late)?.timer;
    timer.toggle(&midnight, late)?;
    timer.finish(&midnight, late + 30 * MINUTE)?;
    let midnight_round = timer.recent()[0].id.clone();
    let midnight_segments = focus_periods::parse(&midnight.list("focus_segments")?);
    let first_day = "2026-12-01";
    let second_day = "2026-12-02";
    let midnight_view =
        focus_periods::clip_to_day(&midnight_segments[0], first_day, late + 31 * MINUTE)
            .context("midnight segment clipped away")?;
    ensure!(
        !midnight_view.ongoing
            && midnight_view.focus_ms() == 30 * MINUTE
            && focus_periods::clip_to_day(&midnight_segments[0], second_day, late + 31 * MINUTE)
                .is_none()
            && focus_periods::display_time(midnight_view.end_ms, first_day).starts_with("次日 ")
            && midnight_segments[0].round_id == midnight_round,
        "23:50–00:20 was not kept in the original study day"
    );

    // A continuous interval crossing 04:00 is split into two study days but
    // remains one round: 10 minutes each, 20 minutes total.
    let cross = Library::open(root.join("cross"))?;
    let early = local_ms(2026, 12, 1, 3, 50);
    let mut timer = Timer::load(&cross, early)?.timer;
    timer.toggle(&cross, early)?;
    timer.finish(&cross, early + 20 * MINUTE)?;
    let cross_id = timer.recent()[0].id.clone();
    let cross_segments = focus_periods::parse(&cross.list("focus_segments")?);
    let first = focus_periods::clip_to_day(&cross_segments[0], "2026-11-30", early + 21 * MINUTE)
        .context("cross-04:00 first day clipped away")?;
    let second = focus_periods::clip_to_day(&cross_segments[0], "2026-12-01", early + 21 * MINUTE)
        .context("cross-04:00 second day clipped away")?;
    ensure!(
        first.focus_ms() == 10 * MINUTE
            && second.focus_ms() == 10 * MINUTE
            && cross_segments[0].round_id == cross_id
            && first.clipped_end
            && second.clipped_start,
        "cross-04:00 interval was not split into 10 + 10 minutes in one round"
    );
    ensure!(
        focus_periods::display_time(first.start_ms, "2026-11-30").starts_with("次日 ")
            && focus_periods::display_time(second.start_ms, "2026-12-01") == "04:00",
        "cross-04:00 labels did not distinguish 次日 from the new study day"
    );
    cases.push(json!(
        "study day boundary: 23:50–00:20 stays in the original day; 03:50–04:10 is 10 + 10 minutes in the same round"
    ));

    // A late start must stay at its recorded minute within the cell.
    // A pause leaves a gap, midnight and 04:00 split the displayed spans,
    // overlapping synced records count once, and focus stops at now.
    let hours = focus_periods::hourly_focus(&midnight_segments, first_day, late + 15 * MINUTE);
    ensure!(
        hours[19].focus_ms == 10 * MINUTE
            && hours[19].focus_spans.as_slice()
                == std::slice::from_ref(&(50 * MINUTE..60 * MINUTE))
            && hours[20].focus_ms == 5 * MINUTE
            && hours[20].focus_spans.as_slice() == std::slice::from_ref(&(0..5 * MINUTE))
            && hours[20].elapsed_ms == 5 * MINUTE
            && hours[21].elapsed_ms == 0,
        "hourly matrix miscounted midnight, current hour or future hours"
    );
    let previous_hours =
        focus_periods::hourly_focus(&cross_segments, "2026-11-30", early + 21 * MINUTE);
    let current_hours =
        focus_periods::hourly_focus(&cross_segments, "2026-12-01", early + 21 * MINUTE);
    ensure!(
        previous_hours[23].focus_ms == 10 * MINUTE
            && previous_hours[23].focus_spans.as_slice()
                == std::slice::from_ref(&(50 * MINUTE..60 * MINUTE))
            && current_hours[0].focus_ms == 10 * MINUTE
            && current_hours[0].focus_spans.as_slice() == std::slice::from_ref(&(0..10 * MINUTE))
            && current_hours[0].elapsed_ms == 11 * MINUTE,
        "hourly matrix did not split focus at 04:00"
    );
    let mut overlapping = segments.clone();
    overlapping.extend(segments.iter().cloned());
    let hours = focus_periods::hourly_focus(&overlapping, &day, start + 60 * MINUTE);
    ensure!(
        hours[5].focus_ms == 42 * MINUTE
            && hours[5].focus_spans.as_slice()
                == [10 * MINUTE..35 * MINUTE, 43 * MINUTE..60 * MINUTE]
            && hours[6].focus_ms == 6 * MINUTE
            && hours[6].focus_spans.as_slice() == std::slice::from_ref(&(0..6 * MINUTE)),
        "hourly matrix misplaced focus, filled pauses or duplicated an overlapping round"
    );
    cases.push(json!(
        "hourly focus matrix: minute positions, pause gaps, midnight, 04:00, and overlaps"
    ));

    // Continuous focus must stay one block across an hour boundary. A real
    // 20:27–21:08 stretch is stored as two adjacent segments (0ms gap) and must
    // still total 41 minutes; a five-minute pause keeps two separate blocks.
    let carry_start = local_ms(2026, 12, 14, 20, 27);
    let carry_split = local_ms(2026, 12, 14, 21, 0);
    let carry_end = local_ms(2026, 12, 14, 21, 8);
    let focus_segment = |id: &str, from: u64, to: u64| focus_periods::Segment {
        id: id.into(),
        round_id: "continuous-round".into(),
        kind: focus_periods::FOCUS.into(),
        started_ms: from,
        ended_ms: Some(to),
        checkpoint_ms: to,
    };
    let contiguous = [
        focus_segment("carry-a", carry_start, carry_split),
        focus_segment("carry-b", carry_split, carry_end),
    ];
    let carry_blocks =
        focus_periods::continuous_focus_blocks(&contiguous, "2026-12-14", carry_end + MINUTE);
    ensure!(
        carry_blocks.len() == 1
            && carry_blocks[0].start_ms == carry_start
            && carry_blocks[0].end_ms == carry_end
            && carry_blocks[0].duration_ms == 41 * MINUTE
            && !carry_blocks[0].ongoing,
        "continuous focus across 21:00 was split or mis-measured: {carry_blocks:?}"
    );
    let carry_hour = focus_periods::continuous_focus_in_hour(
        &carry_blocks,
        local_ms(2026, 12, 14, 20, 0),
        local_ms(2026, 12, 14, 21, 0),
    );
    ensure!(
        carry_hour.len() == 1
            && carry_hour[0].start_ms == carry_start
            && carry_hour[0].end_ms == carry_end,
        "the 20:00 hour returned a clipped block instead of the whole stretch"
    );
    let paused_start = local_ms(2026, 12, 14, 21, 5);
    let separated = [
        focus_segment("gap-a", carry_start, carry_split),
        focus_segment("gap-b", paused_start, carry_end),
    ];
    let separated_blocks =
        focus_periods::continuous_focus_blocks(&separated, "2026-12-14", carry_end + MINUTE);
    ensure!(
        separated_blocks.len() == 2
            && separated_blocks[0].start_ms == carry_start
            && separated_blocks[0].end_ms == carry_split
            && separated_blocks[0].duration_ms == 33 * MINUTE
            && separated_blocks[1].start_ms == paused_start
            && separated_blocks[1].end_ms == carry_end
            && separated_blocks[1].duration_ms == 3 * MINUTE,
        "a five-minute pause was merged into one continuous block: {separated_blocks:?}"
    );
    cases.push(json!(
        "continuous focus 20:27–21:08 stays one 41-minute block across the hour boundary; a five-minute pause keeps two blocks"
    ));

    let utc_ms = |year, month, day, hour, minute| {
        chrono::Utc
            .with_ymd_and_hms(year, month, day, hour, minute, 0)
            .single()
            .unwrap()
            .timestamp_millis() as u64
    };
    if let Ok(zone) = std::env::var("CLARORA_FOCUS_DST_ZONE") {
        let completed_interval = |from, to| focus_periods::Segment {
            id: "offset-fixture".into(),
            round_id: "offset-round".into(),
            kind: focus_periods::FOCUS.into(),
            started_ms: from,
            ended_ms: Some(to),
            checkpoint_ms: to,
        };
        match zone.as_str() {
            "Antarctica/Troll" => {
                let before_gap = utc_ms(2026, 3, 29, 0, 30);
                let hours = focus_periods::hourly_focus(
                    &[completed_interval(before_gap, before_gap + 30 * MINUTE)],
                    "2026-03-28",
                    utc_ms(2026, 3, 30, 0, 0),
                );
                ensure!(
                    hours[20].focus_spans.as_slice()
                        == std::slice::from_ref(&(30 * MINUTE..60 * MINUTE))
                        && hours[21].duration_ms == 0
                        && hours[22].duration_ms == 0
                        && hours[23].duration_ms == 60 * MINUTE,
                    "two-hour clock jump lost or misplaced the adjacent valid hour"
                );
                let first = utc_ms(2026, 10, 24, 23, 10);
                let second = utc_ms(2026, 10, 25, 1, 40);
                let hours = focus_periods::hourly_focus(
                    &[
                        completed_interval(first, first + 10 * MINUTE),
                        completed_interval(second, second + 10 * MINUTE),
                    ],
                    "2026-10-24",
                    utc_ms(2026, 10, 26, 0, 0),
                );
                ensure!(
                    hours[21].duration_ms == 120 * MINUTE
                        && hours[21].focus_ms == 20 * MINUTE
                        && hours[21].focus_spans.as_slice()
                            == [10 * MINUTE..20 * MINUTE, 40 * MINUTE..50 * MINUTE],
                    "repeated wall-clock hour misplaced minutes or lost actual elapsed focus"
                );
            }
            "Asia/Baku" => {
                let first = utc_ms(2015, 3, 29, 0, 0);
                let segment = completed_interval(first, first + 20 * MINUTE);
                let hours = focus_periods::hourly_focus(
                    std::slice::from_ref(&segment),
                    "2015-03-29",
                    first + 40 * MINUTE,
                );
                ensure!(
                    hours[0].duration_ms == 0
                        && hours[1].focus_ms == 20 * MINUTE
                        && focus_periods::clip_to_day(&segment, "2015-03-29", first + 40 * MINUTE)
                            .is_some()
                        && focus_periods::study_day_of(first).as_deref() == Some("2015-03-29"),
                    "skipped 04:00 disagrees between hourly focus, detail and current study day"
                );
            }
            _ => anyhow::bail!("unknown DST fixture: {zone}"),
        }
        cases.push(json!(format!(
            "clock transition at local hour boundaries ({zone})"
        )));
    }

    // Crash while paused must not create a duplicate interval or count offline
    // time as focus.
    let paused_crash = Library::open(root.join("paused-crash"))?;
    let mut timer = Timer::load(&paused_crash, T)?.timer;
    timer.toggle(&paused_crash, T)?;
    timer.toggle(&paused_crash, T + 10 * MINUTE)?;
    let reopened = Timer::load(&paused_crash, T + 20 * MINUTE)?.timer;
    ensure!(
        reopened.paused() && reopened.display_seconds(T + 20 * MINUTE) == 10 * 60,
        "paused crash recovery counted offline focus"
    );
    let paused_segments = focus_periods::parse(&paused_crash.list("focus_segments")?);
    ensure!(
        paused_segments
            .iter()
            .filter(|segment| segment.is_focus())
            .map(|segment| segment.ended_ms.unwrap_or(u64::MAX) - segment.started_ms)
            .sum::<u64>()
            == 10 * MINUTE
            && paused_segments
                .iter()
                .any(|segment| segment.kind == focus_periods::PAUSE && segment.ongoing()),
        "paused crash duplicate/gap: {paused_segments:?}"
    );
    let mut reopened = reopened;
    reopened.toggle(&paused_crash, T + 20 * MINUTE)?;
    reopened.finish(&paused_crash, T + 30 * MINUTE)?;
    let final_segments = focus_periods::parse(&paused_crash.list("focus_segments")?);
    ensure!(
        final_segments
            .iter()
            .filter(|segment| segment.is_focus())
            .count()
            == 2
            && final_segments
                .iter()
                .filter(|segment| segment.kind == focus_periods::PAUSE)
                .count()
                == 1,
        "resume after paused crash created duplicate intervals: {final_segments:?}"
    );
    // Rows from before this feature have only an end time and an actual
    // duration. They must remain visible without inventing a start or pause.
    let legacy_rows = Library::open(root.join("legacy-rows"))?;
    let old_end = local_ms(2026, 12, 2, 10, 0);
    legacy_rows.db()?.execute(
        "INSERT INTO focus_sessions(id,ended_ms,goal_ms,actual_ms,distractions) VALUES('old-round',?,?,?,0)",
        rusqlite::params![old_end as i64, 25 * MINUTE as i64, 40 * MINUTE as i64],
    )?;
    let old = focus_periods::legacy_rounds_for_day(
        &legacy_rows.list("focus_sessions")?,
        "2026-12-02",
        &std::collections::BTreeSet::new(),
    );
    ensure!(
        old == vec![("old-round".into(), old_end, 40 * MINUTE)]
            && focus_periods::parse(&legacy_rows.list("focus_segments")?).is_empty(),
        "legacy focus row was not preserved exactly or generated fake segments: {old:?}"
    );
    // Opening a pre-feature database must create focus_segments without
    // touching existing focus_sessions rows.
    let migration = Library::open(root.join("migration"))?;
    let old_end = local_ms(2026, 12, 3, 10, 0);
    migration.db()?.execute(
        "INSERT INTO focus_sessions(id,ended_ms,goal_ms,actual_ms,distractions) VALUES('migrated-round',?,?,?,0)",
        rusqlite::params![old_end as i64, 25 * MINUTE as i64, 40 * MINUTE as i64],
    )?;
    migration.db()?.execute_batch("DROP TABLE focus_segments")?;
    drop(migration);
    let migrated = Library::open(root.join("migration"))?;
    ensure!(
        migrated.list("focus_segments")?.is_empty() && migrated.list("focus_sessions")?.len() == 1,
        "old database did not migrate focus_segments in place"
    );
    cases.push(json!(
        "old database creates focus_segments without altering legacy rounds"
    ));

    cases.push(json!(
        "legacy focus rows keep their real end time and actual duration without inferred start or pause"
    ));

    cases.push(json!(
        "unexpected exit during focus and pause closes at checkpoint, excludes offline time and does not duplicate intervals"
    ));

    let evidence = root.join("focus-recovery.json");
    fs::write(
        &evidence,
        serde_json::to_vec_pretty(
            &json!({"passed":true,"cases":cases,"database":lib.root.join("clarora.db"),"rounds":rounds}),
        )?,
    )?;
    results.push(json!({"workflow":"最低专注目标/自由延长/中断恢复/实际时长与训练建议","passed":true,"cases":cases.len(),"evidence":evidence}));
    Ok(())
}
