//! Persistence for learning roadmaps inside `ai_records(kind = 'study_plan')`.
//! Reusing `ai_records` requires zero schema migration and automatically participates
//! in SQLite transactions, ZIP backup/restore, and cloud sync journals.
use crate::{
    data::{Library, now},
    study_plan::{RoadmapVisual, StudyPlan},
};
use anyhow::{Context, Result};
use rusqlite::{OptionalExtension, TransactionBehavior, params};

const RECORD_KIND: &str = "study_plan";

pub fn list_plans(lib: &Library) -> Result<Vec<StudyPlan>> {
    let db = lib.db()?;
    let mut stmt = db.prepare(
        "SELECT payload FROM ai_records
         WHERE kind = ?1
         ORDER BY created_at DESC, id DESC",
    )?;
    let rows = stmt.query_map([RECORD_KIND], |row| row.get::<_, String>(0))?;
    let mut plans = Vec::new();
    for payload in rows.flatten() {
        if let Ok(mut plan) = serde_json::from_str::<StudyPlan>(&payload) {
            plan.sync_stamps();
            plans.push(plan);
        }
    }
    plans.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(b.id.cmp(&a.id)));
    Ok(plans)
}

pub fn save_plan(lib: &Library, plan: &StudyPlan) -> Result<()> {
    let mut db = lib.db()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let payload = serde_json::to_string(plan)?;
    tx.execute(
        "INSERT INTO ai_records(id, kind, payload, created_at)
         VALUES(?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO UPDATE SET payload = excluded.payload",
        params![plan.id, RECORD_KIND, payload, plan.created_at],
    )?;
    tx.commit()?;
    Ok(())
}

pub fn delete_plan(lib: &Library, plan_id: &str) -> Result<()> {
    let mut db = lib.db()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "DELETE FROM ai_records WHERE id = ?1 AND kind = ?2",
        params![plan_id, RECORD_KIND],
    )?;
    tx.commit()?;
    Ok(())
}

/// Toggle a single task item atomically and award a station stamp if the station just cleared.
/// Returns `(updated_plan, newly_earned_stamp_label)`.
pub fn toggle_item(
    lib: &Library,
    plan_id: &str,
    item_id: &str,
) -> Result<(StudyPlan, Option<String>)> {
    let mut db = lib.db()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let payload: String = tx
        .query_row(
            "SELECT payload FROM ai_records WHERE id = ?1 AND kind = ?2",
            params![plan_id, RECORD_KIND],
            |row| row.get(0),
        )
        .optional()?
        .context("学习路线不存在")?;
    let mut plan: StudyPlan = serde_json::from_str(&payload).context("无法解析学习路线数据")?;
    let mut newly_earned = None;
    let stamp_time = now();

    for chapter in &mut plan.chapters {
        for station in &mut chapter.stations {
            let was_done = station.is_done();
            let mut touched = false;
            for item in &mut station.items {
                if item.id == item_id {
                    item.done = !item.done;
                    item.done_at = item.done.then(|| stamp_time.clone());
                    touched = true;
                    break;
                }
            }
            if touched {
                let now_done = station.is_done();
                if !was_done
                    && now_done
                    && !plan
                        .visual
                        .stamps
                        .iter()
                        .any(|s| s.station_id == station.id)
                {
                    let label = station.stamp_label.clone();
                    plan.visual.stamps.push(crate::study_plan::StationStamp {
                        station_id: station.id.clone(),
                        label: label.clone(),
                        earned_at: stamp_time.clone(),
                    });
                    newly_earned = Some(label);
                }
            }
        }
    }

    plan.updated_at = stamp_time;
    let updated_payload = serde_json::to_string(&plan)?;
    tx.execute(
        "UPDATE ai_records SET payload = ?1 WHERE id = ?2 AND kind = ?3",
        params![updated_payload, plan_id, RECORD_KIND],
    )?;
    tx.commit()?;
    Ok((plan, newly_earned))
}

/// Update visual preferences (theme, reduced motion, daily budget) atomically.
pub fn update_visual(
    lib: &Library,
    plan_id: &str,
    edit: impl FnOnce(&mut RoadmapVisual),
) -> Result<StudyPlan> {
    let mut db = lib.db()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let payload: String = tx
        .query_row(
            "SELECT payload FROM ai_records WHERE id = ?1 AND kind = ?2",
            params![plan_id, RECORD_KIND],
            |row| row.get(0),
        )
        .optional()?
        .context("学习路线不存在")?;
    let mut plan: StudyPlan = serde_json::from_str(&payload).context("无法解析学习路线数据")?;
    edit(&mut plan.visual);
    plan.updated_at = now();
    let updated_payload = serde_json::to_string(&plan)?;
    tx.execute(
        "UPDATE ai_records SET payload = ?1 WHERE id = ?2 AND kind = ?3",
        params![updated_payload, plan_id, RECORD_KIND],
    )?;
    tx.commit()?;
    Ok(plan)
}
