//! Persist the last studied flashcard per review scope.
//!
//! The flashcard stage is shared by scheduled review and free browsing, with a
//! category filter on top. Each `(due, filter)` pair therefore remembers its
//! own place, stored as one JSON object in `app_settings`. Positions are hints,
//! never requirements: a stored card may have been graded, suspended or deleted
//! since it was written, and corrupt JSON must simply mean "start from the top".
use crate::data::{Card, Library};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SETTING: &str = "flashcard_last_positions";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    pub kind: String,
    pub id: String,
    pub index: usize,
}

/// Stable scope identity: scheduled review vs. free browsing, plus category.
pub fn scope_key(due: bool, filter: &str) -> String {
    format!("{}:{}", if due { "due" } else { "browse" }, filter)
}

fn decode(raw: &str) -> BTreeMap<String, Position> {
    let Ok(serde_json::Value::Object(entries)) = serde_json::from_str(raw) else {
        return BTreeMap::new();
    };
    entries
        .into_iter()
        .filter_map(|(key, value)| {
            let position = serde_json::from_value::<Position>(value).ok()?;
            Some((key, position))
        })
        .collect()
}

pub fn load(lib: &Library, due: bool, filter: &str) -> Option<Position> {
    let raw = lib.setting(SETTING).ok()?;
    decode(&raw).remove(&scope_key(due, filter))
}

pub fn save(lib: &Library, due: bool, filter: &str, card: &Card, index: usize) -> Result<()> {
    let mut positions = decode(&lib.setting(SETTING)?);
    positions.insert(
        scope_key(due, filter),
        Position {
            kind: card.kind.clone(),
            id: card.id.clone(),
            index,
        },
    );
    lib.set_setting(SETTING, &serde_json::to_string(&positions)?)
}

/// Find the saved card again. When it is gone from the queue, keep the
/// progress slot instead of jumping back to the first card.
pub fn resolve_index(cards: &[Card], saved: &Position) -> usize {
    if cards.is_empty() {
        return 0;
    }
    cards
        .iter()
        .position(|card| card.kind == saved.kind && card.id == saved.id)
        .unwrap_or_else(|| saved.index.min(cards.len() - 1))
}
