//! Sanitized, token-budgeted study material inventory collected from local `Library`.
use crate::{
    data::Library,
    speaking,
    study_plan::{MaterialRef, PlanGoal},
    video_library, writing,
};
use anyhow::Result;
use std::{collections::BTreeSet, fs};

pub const MAX_MANIFEST_CHARS: usize = 24_000;

#[derive(Clone, Debug, Default)]
pub struct AudioSummary {
    pub id: String,
    pub title: String,
    pub practice_name: String,
    pub has_subtitle: bool,
    pub listened_seconds: f64,
    pub created_at: String,
}

#[derive(Clone, Debug, Default)]
pub struct VideoSummary {
    pub id: String,
    pub title: String,
    pub group: String,
    pub part_count: usize,
    pub current_part: Option<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct SpeakingSummary {
    pub id: String,
    pub name: String,
    pub tags: Vec<String>,
    pub question_count: usize,
}

#[derive(Clone, Debug, Default)]
pub struct WritingSummary {
    pub id: String,
    pub title: String,
    pub has_answer: bool,
}

#[derive(Clone, Debug, Default)]
pub struct DocSummary {
    pub file_name: String,
}

#[derive(Clone, Debug, Default)]
pub struct FlashcardSummary {
    pub total_cards: usize,
    pub due_cards: usize,
}

#[derive(Clone, Debug, Default)]
pub struct MaterialInventory {
    pub audios: Vec<AudioSummary>,
    pub videos: Vec<VideoSummary>,
    pub speaking_groups: Vec<SpeakingSummary>,
    pub writing_entries: Vec<WritingSummary>,
    pub documents: Vec<DocSummary>,
    pub flashcards: FlashcardSummary,
    pub recent_focus_minutes: u64,
}

impl MaterialInventory {
    pub fn total_items(&self) -> usize {
        self.audios.len()
            + self.videos.len()
            + self.speaking_groups.len()
            + self.writing_entries.len()
            + self.documents.len()
            + usize::from(self.flashcards.total_cards > 0)
    }
}

pub fn collect_inventory(lib: &Library, goal: &PlanGoal) -> Result<MaterialInventory> {
    let db = lib.db()?;
    let mut inv = MaterialInventory::default();

    if goal.include_audio {
        // Prioritize unlistened audios first, and newest uploaded audios first
        // so freshly imported material is always scheduled ahead of old backlog.
        let mut stmt = db.prepare(
            "SELECT a.id, a.name, COALESCE(p.name, ''), COALESCE(a.subtitle_uri, ''),
                    COALESCE(s.listen_seconds, 0), COALESCE(a.created_at, '')
             FROM listening_audios a
             LEFT JOIN listening_practices p ON p.id = a.practice_id
             LEFT JOIN audio_stats s ON s.audio_id = a.id
             ORDER BY CASE WHEN COALESCE(s.listen_seconds, 0) < 30 THEN 0 ELSE 1 END ASC,
                      a.created_at DESC,
                      a.id DESC
             LIMIT 48",
        )?;
        let rows = stmt.query_map([], |row| {
            let sub: String = row.get(3)?;
            let created: String = row.get(5)?;
            Ok(AudioSummary {
                id: row.get(0)?,
                title: sanitize_title(&row.get::<_, String>(1)?),
                practice_name: sanitize_title(&row.get::<_, String>(2)?),
                has_subtitle: !sub.trim().is_empty(),
                listened_seconds: row.get(4)?,
                created_at: created.chars().take(10).collect(),
            })
        })?;
        for row in rows.flatten() {
            if !row.id.is_empty() {
                inv.audios.push(row);
            }
        }
    }

    if goal.include_video
        && let Ok(collection) = video_library::Collection::load(lib)
    {
        for v in collection.items.into_iter().rev().take(48) {
            let title = if v.title.trim().is_empty() {
                v.path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            } else {
                v.title
            };
            let (part_count, current_part) = match &v.series {
                Some(series) => (series.parts.len(), series.current.map(|i| i + 1)),
                None => (1, None),
            };
            inv.videos.push(VideoSummary {
                id: v.id,
                title: sanitize_title(&title),
                group: sanitize_title(&v.group),
                part_count,
                current_part,
            });
        }
    }

    if goal.include_speaking
        && let Ok(groups) = speaking::list_groups(lib)
    {
        let questions = speaking::list(lib).unwrap_or_default();
        for group in groups.into_iter().take(24) {
            let count = questions.iter().filter(|q| q.group_id == group.id).count();
            inv.speaking_groups.push(SpeakingSummary {
                id: group.id,
                name: sanitize_title(&group.name),
                tags: group.tags.into_iter().map(|t| sanitize_title(&t)).collect(),
                question_count: count,
            });
        }
    }

    if goal.include_writing
        && let Ok(entries) = writing::list(lib)
    {
        for entry in entries.into_iter().take(24) {
            inv.writing_entries.push(WritingSummary {
                id: entry.id,
                title: sanitize_title(&entry.title),
                has_answer: !entry.answer.trim().is_empty(),
            });
        }
    }

    if goal.include_docs {
        let docs_dir = lib.root.join("documents");
        if let Ok(entries) = fs::read_dir(&docs_dir) {
            let mut docs: Vec<(std::time::SystemTime, String)> = entries
                .flatten()
                .filter(|e| e.path().is_file())
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    let lower = name.to_ascii_lowercase();
                    let ok = lower.ends_with(".pdf")
                        || lower.ends_with(".epub")
                        || lower.ends_with(".txt")
                        || lower.ends_with(".md");
                    let mtime = e
                        .metadata()
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .unwrap_or(std::time::UNIX_EPOCH);
                    ok.then_some((mtime, name))
                })
                .collect();
            docs.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            for (_, file_name) in docs.into_iter().take(24) {
                inv.documents.push(DocSummary { file_name });
            }
        }
    }

    if goal.include_flashcards {
        let total_cards: i64 = db
            .query_row(
                "SELECT (SELECT COUNT(*) FROM words)
                      + (SELECT COUNT(*) FROM sentence_cards)
                      + (SELECT COUNT(*) FROM clip_cards)
                      + (SELECT COUNT(*) FROM video_clips)
                      + (SELECT COUNT(*) FROM ai_cards)",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);
        let due_cards: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM review_schedule WHERE suspended = 0 AND julianday(due_at) <= julianday('now')",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);
        inv.flashcards = FlashcardSummary {
            total_cards: total_cards.max(0) as usize,
            due_cards: due_cards.max(0) as usize,
        };
    }

    let cutoff_ms = chrono::Utc::now().timestamp_millis() - 14 * 86_400 * 1000;
    let focus_ms: i64 = db
        .query_row(
            "SELECT COALESCE(SUM(actual_ms), 0)
             FROM focus_sessions
             WHERE ended_ms >= ?1",
            [cutoff_ms],
            |row| row.get(0),
        )
        .unwrap_or(0);
    inv.recent_focus_minutes = (focus_ms.max(0) as u64) / 60_000;

    Ok(inv)
}

/// Remove path-like prefixes and control chars so no local absolute path leaks.
pub(crate) fn sanitize_title(raw: &str) -> String {
    let cleaned = raw
        .replace(['\r', '\n', '\t'], " ")
        .trim()
        .chars()
        .take(80)
        .collect::<String>();
    if cleaned.starts_with('/') || cleaned.contains(":\\") {
        std::path::Path::new(&cleaned)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    } else {
        cleaned
    }
}

/// Build deterministic, sanitized manifest text + set of valid `MaterialRef` strings.
pub fn build_manifest(inv: &MaterialInventory, goal: &PlanGoal) -> (String, BTreeSet<String>) {
    let mut allowed = BTreeSet::new();
    let mut out = String::new();
    out.push_str("<materials>\n");

    if goal.include_flashcards {
        let r = MaterialRef::Flashcard("all".into()).to_ref_string();
        allowed.insert(r.clone());
        out.push_str(&format!(
            "[Flashcards] ref={r} total={} due={}\n",
            inv.flashcards.total_cards, inv.flashcards.due_cards
        ));
    }

    if goal.include_video {
        out.push_str(&format!(
            "[Videos] count={} (newest first)\n",
            inv.videos.len()
        ));
        for v in inv.videos.iter().take(24) {
            let r = MaterialRef::Video(v.id.clone()).to_ref_string();
            allowed.insert(r.clone());
            let parts = match v.current_part {
                Some(cur) if v.part_count > 1 => format!("P{cur}/{}", v.part_count),
                _ if v.part_count > 1 => format!("{}P", v.part_count),
                _ => "1P".into(),
            };
            let grp = if v.group.is_empty() {
                String::new()
            } else {
                format!(" group={}", v.group)
            };
            out.push_str(&format!("- ref={r} title=\"{}\" {parts}{grp}\n", v.title));
        }
        if inv.videos.len() > 24 {
            out.push_str(&format!(
                "... 其余 {} 个视频已汇总\n",
                inv.videos.len() - 24
            ));
        }
    }

    if goal.include_audio {
        out.push_str(&format!(
            "[Audios] count={} (unlistened & newest first)\n",
            inv.audios.len()
        ));
        for a in inv.audios.iter().take(24) {
            let r = MaterialRef::Audio(a.id.clone()).to_ref_string();
            allowed.insert(r.clone());
            let sub = if a.has_subtitle { "sub=yes" } else { "sub=no" };
            let added = if a.created_at.is_empty() {
                String::new()
            } else {
                format!(" added={}", a.created_at)
            };
            out.push_str(&format!(
                "- ref={r} title=\"{}\" group=\"{}\" {sub} listened={}s{added}\n",
                a.title, a.practice_name, a.listened_seconds as u64
            ));
        }
        if inv.audios.len() > 24 {
            out.push_str(&format!(
                "... 其余 {} 条音频已汇总\n",
                inv.audios.len() - 24
            ));
        }
    }

    if goal.include_speaking {
        out.push_str(&format!(
            "[SpeakingGroups] count={}\n",
            inv.speaking_groups.len()
        ));
        for s in inv.speaking_groups.iter().take(12) {
            let r = MaterialRef::SpeakingGroup(s.id.clone()).to_ref_string();
            allowed.insert(r.clone());
            out.push_str(&format!(
                "- ref={r} name=\"{}\" questions={}\n",
                s.name, s.question_count
            ));
        }
    }

    if goal.include_writing {
        out.push_str(&format!("[Writing] count={}\n", inv.writing_entries.len()));
        for w in inv.writing_entries.iter().take(12) {
            let r = MaterialRef::Writing(w.id.clone()).to_ref_string();
            allowed.insert(r.clone());
            out.push_str(&format!(
                "- ref={r} title=\"{}\" drafted={}\n",
                w.title, w.has_answer
            ));
        }
    }

    if goal.include_docs {
        out.push_str(&format!("[Documents] count={}\n", inv.documents.len()));
        for d in inv.documents.iter().take(12) {
            let r = MaterialRef::Document(d.file_name.clone()).to_ref_string();
            allowed.insert(r.clone());
            out.push_str(&format!("- ref={r} file=\"{}\"\n", d.file_name));
        }
    }

    out.push_str(&format!(
        "[FocusRhythm] recent_14d_minutes={}\n",
        inv.recent_focus_minutes
    ));
    out.push_str("</materials>");

    if out.chars().count() > MAX_MANIFEST_CHARS {
        let mut truncated: String = out.chars().take(MAX_MANIFEST_CHARS - 24).collect();
        truncated.push_str("\n...</materials>");
        out = truncated;
    }

    (out, allowed)
}
