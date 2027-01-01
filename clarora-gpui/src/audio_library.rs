//! Audio management state is separate from the currently playing material.
use crate::{
    data::{Library, Row, text},
    subtitles::{self, Cue},
};
use anyhow::{Context, Result, ensure};
use chrono::NaiveDate;
use std::{cmp::Ordering, collections::BTreeSet, fs, path::Path};

/// Case-insensitive natural name order used by management and learning queues.
/// Numeric runs compare by value, so `TOEFL26_L5` sorts before `TOEFL26_L25`.
pub fn compare_audio_names(left: &str, right: &str) -> Ordering {
    let left = left
        .trim()
        .chars()
        .flat_map(char::to_lowercase)
        .collect::<Vec<_>>();
    let right = right
        .trim()
        .chars()
        .flat_map(char::to_lowercase)
        .collect::<Vec<_>>();
    let (mut i, mut j) = (0, 0);
    while i < left.len() && j < right.len() {
        if left[i].is_ascii_digit() && right[j].is_ascii_digit() {
            let left_start = i;
            while i < left.len() && left[i].is_ascii_digit() {
                i += 1;
            }
            let right_start = j;
            while j < right.len() && right[j].is_ascii_digit() {
                j += 1;
            }
            let left_digits = &left[left_start..i];
            let right_digits = &right[right_start..j];
            let left_sig = left_digits
                .iter()
                .position(|ch| *ch != '0')
                .map_or(&left_digits[left_digits.len()..], |start| {
                    &left_digits[start..]
                });
            let right_sig = right_digits
                .iter()
                .position(|ch| *ch != '0')
                .map_or(&right_digits[right_digits.len()..], |start| {
                    &right_digits[start..]
                });
            let order = left_sig
                .len()
                .cmp(&right_sig.len())
                .then_with(|| left_sig.cmp(right_sig))
                .then_with(|| left_digits.len().cmp(&right_digits.len()));
            if order != Ordering::Equal {
                return order;
            }
            continue;
        }
        let order = left[i].cmp(&right[j]);
        if order != Ordering::Equal {
            return order;
        }
        i += 1;
        j += 1;
    }
    left.len().cmp(&right.len())
}

/// Suggest an unused local-date name without creating a practice group.
pub fn default_practice_name(practices: &[Row], date: NaiveDate) -> String {
    let names: BTreeSet<_> = practices
        .iter()
        .map(|row| text(row, "name").trim().to_string())
        .collect();
    let base = date.format("%Y-%m-%d").to_string();
    let mut name = base.clone();
    let mut suffix = 2;
    while names.contains(&name) {
        name = format!("{base} ({suffix})");
        suffix += 1;
    }
    name
}

pub struct ShortMergeSuggestion {
    pub group: String,
    pub items: Vec<crate::audio_tools::ShortAudioCandidate>,
    pub selected: BTreeSet<String>,
    pub dismissed: bool,
}

impl ShortMergeSuggestion {
    pub fn new(group: String, items: Vec<crate::audio_tools::ShortAudioCandidate>) -> Self {
        let selected = items
            .iter()
            .filter(|item| item.is_short)
            .take(500)
            .map(|item| item.id.clone())
            .collect();
        Self {
            group,
            items,
            selected,
            dismissed: false,
        }
    }

    pub fn short_count(&self) -> usize {
        self.items.iter().filter(|item| item.is_short).count()
    }

    pub fn short_duration(&self) -> f64 {
        self.items
            .iter()
            .filter(|item| item.is_short)
            .map(|item| item.duration)
            .sum()
    }

    pub fn selected_count(&self) -> usize {
        self.items
            .iter()
            .filter(|item| self.selected.contains(&item.id))
            .count()
    }

    pub fn selected_duration(&self) -> f64 {
        self.items
            .iter()
            .filter(|item| self.selected.contains(&item.id))
            .map(|item| item.duration)
            .sum()
    }

    pub fn has_mixed_subtitles(&self) -> bool {
        let mut with_sub = false;
        let mut without_sub = false;
        for item in self
            .items
            .iter()
            .filter(|item| self.selected.contains(&item.id))
        {
            if item.has_subtitle {
                with_sub = true;
            } else {
                without_sub = true;
            }
        }
        with_sub && without_sub
    }

    pub fn prune(&mut self, rows: &[Row], merges: &crate::audio_tools::Catalog) {
        self.items.retain(|item| {
            !merges.hidden(&item.id)
                && rows
                    .iter()
                    .any(|r| text(r, "id") == item.id && text(r, "practice_id") == self.group)
        });
        let valid: BTreeSet<&str> = self.items.iter().map(|item| item.id.as_str()).collect();
        self.selected.retain(|id| valid.contains(id.as_str()));
    }
}

/// Interactive state for managing / culling segments inside a merged audio.
#[derive(Clone, Debug)]
pub struct MergeManageState {
    pub target_id: String,
    pub target_name: String,
    pub group: String,
    pub items: Vec<crate::audio_tools::MergeMemberItem>,
    /// `(member_id, action)` armed by first click; clicking the same action
    /// a second time executes immediately.
    pub pending_action: Option<(String, crate::audio_tools::MergeMemberDecision)>,
    /// Source audio currently playing inside the merged track when the panel was opened.
    pub active_source_id: Option<String>,
    /// Source audio currently being previewed inside the management panel.
    pub previewing_id: Option<String>,
}

impl MergeManageState {
    pub fn new(
        target_id: String,
        target_name: String,
        group: String,
        items: Vec<crate::audio_tools::MergeMemberItem>,
        active_source_id: Option<String>,
    ) -> Self {
        Self {
            target_id,
            target_name,
            group,
            items,
            pending_action: None,
            active_source_id,
            previewing_id: None,
        }
    }

    pub fn is_pending(&self, id: &str, decision: crate::audio_tools::MergeMemberDecision) -> bool {
        self.pending_action
            .as_ref()
            .is_some_and(|(pending_id, pending_dec)| pending_id == id && *pending_dec == decision)
    }
}

pub struct State {
    pub selected: String,
    pub renaming: Option<RenameTarget>,
    /// all / attached subtitle / missing subtitle / starred
    pub filter: u8,
    /// newest / name / oldest
    pub sort: u8,
    pub tool: String,
    pub batch: bool,
    pub pending_delete: Vec<String>,
    pub preview: Vec<Cue>,
    pub subtitle_count: usize,
    pub subtitle_ids: BTreeSet<String>,
    pub starred: BTreeSet<String>,
    pub merges: crate::audio_tools::Catalog,
    pub show_sources: bool,
    pub short_merge: Option<ShortMergeSuggestion>,
    pub merge_manage: Option<MergeManageState>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            selected: String::new(),
            renaming: None,
            filter: 0,
            // Name order is the quiet default for a navigator; recency remains explicit.
            sort: 1,
            tool: String::new(),
            batch: false,
            pending_delete: Vec::new(),
            preview: Vec::new(),
            subtitle_count: 0,
            subtitle_ids: BTreeSet::new(),
            starred: BTreeSet::new(),
            merges: crate::audio_tools::Catalog::default(),
            show_sources: false,
            short_merge: None,
            merge_manage: None,
        }
    }
}

pub struct RenameTarget {
    pub id: String,
    pub group: String,
}

impl State {
    pub fn begin_rename(&mut self, group: &str, rows: &[Row], key: &str) -> Result<String> {
        let row = rows
            .iter()
            .find(|r| text(r, "id") == key && text(r, "practice_id") == group)
            .context("音频已不存在")?;
        self.selected = key.to_string();
        self.renaming = Some(RenameTarget {
            id: key.to_string(),
            group: group.to_string(),
        });
        Ok(text(row, "name"))
    }

    pub fn cancel_rename(&mut self) {
        self.renaming = None;
    }

    pub fn save_rename(&mut self, lib: &Library, group: &str, name: &str) -> Result<()> {
        let target = self.renaming.as_ref().context("请先双击音频名称")?;
        ensure!(target.group == group, "练习组已切换，请重新选择音频");
        lib.rename_audio(&target.id, name, Some(group))?;
        self.renaming = None;
        Ok(())
    }

    pub fn prune_short_merge(&mut self, group: &str, rows: &[Row]) {
        if let Some(suggestion) = self.short_merge.as_mut() {
            if suggestion.group != group {
                self.short_merge = None;
                if self.tool == "merge-suggest" {
                    self.tool.clear();
                }
            } else {
                suggestion.prune(rows, &self.merges);
                if suggestion.items.len() < 2 {
                    self.short_merge = None;
                    if self.tool == "merge-suggest" {
                        self.tool.clear();
                    }
                }
            }
        }
    }

    pub fn sync(&mut self, group: &str, rows: &[Row]) {
        if self.renaming.as_ref().is_some_and(|target| {
            target.group != group
                || !rows
                    .iter()
                    .any(|r| text(r, "id") == target.id && text(r, "practice_id") == target.group)
        }) {
            self.cancel_rename();
        }
        self.subtitle_ids = rows
            .iter()
            .filter(|r| Path::new(&text(r, "subtitle_uri")).is_file())
            .map(|r| text(r, "id"))
            .collect();
        self.prune_short_merge(group, rows);
        if !rows
            .iter()
            .any(|r| text(r, "id") == self.selected && text(r, "practice_id") == group)
        {
            self.selected = self
                .visible(rows, group, "")
                .first()
                .map(|r| text(r, "id"))
                .unwrap_or_default();
        }
        self.preview.clear();
        self.subtitle_count = 0;
        if let Some(row) = rows.iter().find(|r| text(r, "id") == self.selected)
            && let Ok(body) = fs::read_to_string(text(row, "subtitle_uri"))
        {
            let cues = subtitles::parse(&body);
            self.subtitle_count = cues.len();
            self.preview = cues.into_iter().take(5).collect();
        }
    }
    pub fn visible<'a>(&self, rows: &'a [Row], group: &str, query: &str) -> Vec<&'a Row> {
        let query = query.trim().to_lowercase();
        let mut rows: Vec<_> = rows
            .iter()
            .filter(|r| {
                text(r, "practice_id") == group
                    && text(r, "name").to_lowercase().contains(&query)
                    && (self.show_sources || !self.merges.hidden(&text(r, "id")))
                    && match self.filter {
                        1 => self.subtitle_ids.contains(&text(r, "id")),
                        2 => !self.subtitle_ids.contains(&text(r, "id")),
                        3 => self.starred.contains(&text(r, "id")),
                        _ => true,
                    }
            })
            .collect();
        rows.sort_by(|a, b| {
            let order = match self.sort {
                1 => compare_audio_names(&text(a, "name"), &text(b, "name")),
                2 => text(a, "created_at").cmp(&text(b, "created_at")),
                _ => text(b, "created_at").cmp(&text(a, "created_at")),
            };
            order.then_with(|| text(a, "id").cmp(&text(b, "id")))
        });
        rows
    }
    /// Checked rows keep the current sort even when search/filter hides a checked item.
    pub fn ordered_checked(
        &self,
        rows: &[Row],
        group: &str,
        checked: &BTreeSet<String>,
    ) -> Vec<Row> {
        let selection = Self {
            sort: self.sort,
            show_sources: true,
            ..Default::default()
        };
        selection
            .visible(rows, group, "")
            .into_iter()
            .filter(|r| checked.contains(&text(r, "id")))
            .cloned()
            .collect()
    }
}
pub fn scoped_ids(rows: &[Row], group: &str, checked: &BTreeSet<String>) -> Vec<String> {
    rows.iter()
        .filter(|r| text(r, "practice_id") == group && checked.contains(&text(r, "id")))
        .map(|r| text(r, "id"))
        .collect()
}
pub fn rename(lib: &Library, table: &str, key: &str, name: &str) -> Result<()> {
    match table {
        "listening_practices" => lib.rename_practice(key, name),
        "listening_audios" => lib.rename_audio(key, name, None),
        _ => anyhow::bail!("不支持的名称操作"),
    }
}

pub fn move_records(lib: &Library, source: &str, destination: &str, ids: &[String]) -> Result<()> {
    lib.move_audio_records(source, destination, ids)
}

pub fn delete_records(lib: &Library, source: &str, ids: &[String]) -> Result<()> {
    lib.delete_audio_records(source, ids)
}
