//! Unified knowledge base: Skills, annotations and notes in one read/write view.
//! Skill storage stays in `learning-skills.md`; annotations and notes keep
//! their existing stores and are loaded only on page entry/reactivation.
use super::*;
use clarora_gpui::annotations::{self, Annotation};
use clarora_gpui::learning_skills::Skill;
use gpui_component::StyledExt;

const LIST_LIMIT: usize = 500;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Filter {
    #[default]
    All,
    Skill,
    Annotation,
    Note,
}

impl Filter {
    pub(super) fn from_tag(tag: &str) -> Option<Self> {
        match tag.trim() {
            "all" => Some(Self::All),
            "skill" => Some(Self::Skill),
            "annotation" => Some(Self::Annotation),
            "note" => Some(Self::Note),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Selection {
    Skill(String),
    Annotation(String),
    Note(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AnnotationSource {
    Audio,
    Video,
    Card,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct AnnotationEntry {
    pub id: String,
    pub quote: String,
    pub note: String,
    pub cue_text: String,
    pub source: AnnotationSource,
    pub target_id: String,
    pub source_detail: String,
    pub card_kind: String,
    pub start: f64,
    pub end: f64,
    pub when: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NoteSource {
    Card,
    Audio,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NoteEntry {
    pub id: String,
    pub title: String,
    pub body: String,
    pub source: NoteSource,
    pub target_kind: String,
    pub target_id: String,
    pub source_detail: String,
    pub when: String,
}

#[derive(Clone, Debug, Default)]
pub(super) struct State {
    pub filter: Filter,
    pub annotations: Vec<AnnotationEntry>,
    pub notes: Vec<NoteEntry>,
    pub selected: Option<Selection>,
    pub error: String,
}

impl State {
    pub(super) fn new(lib: &Library) -> Self {
        let mut state = Self::default();
        state.reload(lib);
        state
    }

    pub(super) fn reload(&mut self, lib: &Library) {
        let mut errors = Vec::new();
        let card_fronts = load_card_fronts(lib);
        match load_annotations(lib, &card_fronts) {
            Ok(items) => self.annotations = items,
            Err(error) => {
                self.annotations.clear();
                errors.push(format!("批注读取失败：{error:#}"));
            }
        }
        match load_notes(lib, &card_fronts) {
            Ok(items) => self.notes = items,
            Err(error) => {
                self.notes.clear();
                errors.push(format!("笔记读取失败：{error:#}"));
            }
        }
        self.error = errors.join(" · ");
        match &self.selected {
            Some(Selection::Annotation(id))
                if !self.annotations.iter().any(|item| item.id == *id) =>
            {
                self.selected = None;
            }
            Some(Selection::Note(id)) if !self.notes.iter().any(|item| item.id == *id) => {
                self.selected = None;
            }
            _ => {}
        }
    }
}

fn compact(text: &str, max_chars: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = line.chars();
    let mut output: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        output.push('…');
    }
    output
}

fn card_kind_label(kind: &str, ui: UiLang) -> &'static str {
    match kind {
        "word" => ui.text("单词卡", "Tarjeta de palabra"),
        "sentence" => ui.text("句子卡", "Tarjeta de frase"),
        "ai" => ui.text("AI 问答卡", "Tarjeta de IA"),
        "clip" => ui.text("音频片段卡", "Tarjeta de audio"),
        "video" => ui.text("视频片段卡", "Tarjeta de vídeo"),
        _ => ui.text("闪卡", "Tarjeta"),
    }
}

fn card_exists(lib: &Library, kind: &str, id: &str) -> bool {
    let table = match kind {
        "word" => "words",
        "sentence" => "sentence_cards",
        "ai" => "ai_cards",
        "clip" => "clip_cards",
        "video" => "video_clips",
        _ => return false,
    };
    lib.rows(
        &format!("SELECT 1 FROM {table} WHERE id=?1 LIMIT 1"),
        &[id.to_string().into()],
    )
    .ok()
    .is_some_and(|rows| !rows.is_empty())
}

type CardFrontMap = std::collections::HashMap<(String, String), String>;

fn load_card_fronts(lib: &Library) -> CardFrontMap {
    let mut fronts = CardFrontMap::new();
    let Ok(db) = lib.db() else {
        return fronts;
    };
    for (kind, table, column) in [
        ("word", "words", "word"),
        ("sentence", "sentence_cards", "text"),
        ("ai", "ai_cards", "question"),
        ("clip", "clip_cards", "en_text"),
        ("video", "video_clips", "en_text"),
    ] {
        let sql = format!("SELECT id, {column} FROM {table}");
        let Ok(mut stmt) = db.prepare(&sql) else {
            continue;
        };
        let Ok(rows) = stmt.query_map([], |row| {
            let id: String = row.get::<_, Option<String>>(0)?.unwrap_or_default();
            let front: String = row.get::<_, Option<String>>(1)?.unwrap_or_default();
            Ok((id, front))
        }) else {
            continue;
        };
        for row in rows.flatten() {
            if !row.0.is_empty() && !row.1.is_empty() {
                fronts.insert((kind.to_string(), row.0), row.1);
            }
        }
    }
    fronts
}

fn card_target_label(fronts: &CardFrontMap, target_id: &str) -> (String, String) {
    let Some((kind, id)) = target_id.split_once(':') else {
        return (String::new(), compact(target_id, 40));
    };
    let front = fronts
        .get(&(kind.to_string(), id.to_string()))
        .map(|value| compact(value, 40))
        .filter(|value| !value.is_empty())
        .unwrap_or_default();
    (kind.to_string(), front)
}

fn load_annotations(lib: &Library, card_fronts: &CardFrontMap) -> Result<Vec<AnnotationEntry>> {
    let audio_names = lib
        .rows("SELECT id,name FROM listening_audios", &[])?
        .into_iter()
        .map(|row| (text(&row, "id"), text(&row, "name")))
        .collect::<std::collections::HashMap<_, _>>();
    let rows = lib.rows(
        "SELECT payload FROM ai_records WHERE kind=?1 ORDER BY created_at DESC, id DESC LIMIT ?2",
        &[
            annotations::KIND.to_string().into(),
            (LIST_LIMIT as i64).into(),
        ],
    )?;
    let mut entries = Vec::new();
    for row in &rows {
        let Ok(annotation) = serde_json::from_str::<Annotation>(&text(row, "payload")) else {
            eprintln!("跳过损坏的批注记录");
            continue;
        };
        let quote = annotation.quote.trim().to_string();
        let note = annotation.note.trim().to_string();
        if quote.is_empty() && note.is_empty() {
            continue;
        }
        let (source, source_detail, card_kind) = match annotation.target_kind.as_str() {
            annotations::AUDIO => {
                let name = audio_names
                    .get(&annotation.target_id)
                    .map(|name| compact(name, 40))
                    .unwrap_or_default();
                (AnnotationSource::Audio, name, String::new())
            }
            annotations::VIDEO => (AnnotationSource::Video, String::new(), String::new()),
            annotations::CARD => {
                let (kind, front) = card_target_label(card_fronts, &annotation.target_id);
                (AnnotationSource::Card, front, kind)
            }
            other => (AnnotationSource::Video, compact(other, 32), String::new()),
        };
        let when = if annotation.updated_at.trim().is_empty() {
            annotation.created_at
        } else {
            annotation.updated_at
        };
        entries.push(AnnotationEntry {
            id: annotation.id,
            quote,
            note,
            cue_text: annotation.cue_text.trim().to_string(),
            source,
            target_id: annotation.target_id,
            source_detail,
            card_kind,
            start: annotation.start,
            end: annotation.end,
            when,
        });
    }
    entries.sort_by(|left, right| {
        right
            .when
            .cmp(&left.when)
            .then_with(|| right.id.cmp(&left.id))
    });
    Ok(entries)
}

fn load_notes(lib: &Library, card_fronts: &CardFrontMap) -> Result<Vec<NoteEntry>> {
    let mut notes = Vec::new();
    let card_rows = lib.rows(
        "SELECT id,payload,created_at FROM ai_records WHERE kind=?1 ORDER BY created_at DESC, id DESC LIMIT ?2",
        &[
            annotations::CARD_NOTE_KIND.to_string().into(),
            (LIST_LIMIT as i64).into(),
        ],
    )?;
    for row in &card_rows {
        let payload: serde_json::Value = match serde_json::from_str(&text(row, "payload")) {
            Ok(value) => value,
            Err(_) => continue,
        };
        let body = payload["content"].as_str().unwrap_or_default().trim();
        if body.is_empty() {
            continue;
        }
        let target_kind = payload["target_kind"].as_str().unwrap_or_default().trim();
        let target_id = payload["target_id"].as_str().unwrap_or_default().trim();
        let front = card_fronts
            .get(&(target_kind.to_string(), target_id.to_string()))
            .map(|value| compact(value, 40))
            .filter(|value| !value.is_empty())
            .unwrap_or_default();
        let row_id = text(row, "id");
        let stable = if !target_kind.is_empty() && !target_id.is_empty() {
            format!("card:{target_kind}:{target_id}")
        } else {
            row_id.clone()
        };
        notes.push(NoteEntry {
            id: stable,
            title: front,
            body: body.to_string(),
            source: NoteSource::Card,
            target_kind: target_kind.to_string(),
            target_id: target_id.to_string(),
            source_detail: String::new(),
            when: text(row, "created_at"),
        });
    }
    let audio_rows = lib.rows(
        "SELECT id,name,note,created_at FROM listening_audios WHERE TRIM(note) <> '' ORDER BY created_at DESC, id DESC LIMIT ?1",
        &[(LIST_LIMIT as i64).into()],
    )?;
    for row in &audio_rows {
        let body = text(row, "note").trim().to_string();
        if body.is_empty() {
            continue;
        }
        let audio_id = text(row, "id");
        let name = compact(&text(row, "name"), 40);
        notes.push(NoteEntry {
            id: format!("audio:{audio_id}"),
            title: name,
            body,
            source: NoteSource::Audio,
            target_kind: "audio".to_string(),
            target_id: audio_id,
            source_detail: String::new(),
            when: text(row, "created_at"),
        });
    }
    notes.sort_by(|left, right| {
        right
            .when
            .cmp(&left.when)
            .then_with(|| right.id.cmp(&left.id))
    });
    Ok(notes)
}

fn note_title(entry: &NoteEntry, ui: UiLang) -> String {
    if !entry.title.is_empty() {
        return entry.title.clone();
    }
    match entry.source {
        NoteSource::Card => ui.text("卡片笔记", "Nota de tarjeta").to_string(),
        NoteSource::Audio => ui.text("音频笔记", "Nota de audio").to_string(),
    }
}

fn annotation_source_label(entry: &AnnotationEntry, ui: UiLang) -> String {
    match entry.source {
        AnnotationSource::Audio => {
            let label = ui.text("音频", "Audio");
            if entry.source_detail.is_empty() {
                label.to_string()
            } else {
                format!("{label} · {}", entry.source_detail)
            }
        }
        AnnotationSource::Video => {
            let label = ui.text("视频字幕", "Subtítulos de vídeo");
            if entry.source_detail.is_empty() {
                label.to_string()
            } else {
                format!("{label} · {}", entry.source_detail)
            }
        }
        AnnotationSource::Card => {
            let label = if entry.card_kind.is_empty() {
                ui.text("闪卡", "Tarjeta").to_string()
            } else {
                format!(
                    "{} · {}",
                    ui.text("闪卡", "Tarjeta"),
                    card_kind_label(&entry.card_kind, ui)
                )
            };
            if entry.source_detail.is_empty() {
                label
            } else {
                format!("{label} · {}", entry.source_detail)
            }
        }
    }
}

fn note_source_label(entry: &NoteEntry, ui: UiLang) -> String {
    match entry.source {
        NoteSource::Card => ui.text("卡片笔记", "Nota de tarjeta").to_string(),
        NoteSource::Audio => ui.text("音频笔记", "Nota de audio").to_string(),
    }
}

fn format_seconds(seconds: f64) -> String {
    let total = seconds.max(0.).round() as u64;
    format!("{:02}:{:02}", total / 60, total % 60)
}

fn skill_matches(skill: &Skill, query: &str) -> bool {
    query.is_empty()
        || skill.title.to_lowercase().contains(query)
        || skill.summary.to_lowercase().contains(query)
        || skill
            .patterns
            .iter()
            .any(|value| value.to_lowercase().contains(query))
        || skill
            .examples
            .iter()
            .any(|value| value.to_lowercase().contains(query))
        || skill
            .sources
            .iter()
            .any(|value| value.to_lowercase().contains(query))
}

fn annotation_matches(entry: &AnnotationEntry, query: &str, ui: UiLang) -> bool {
    query.is_empty()
        || entry.quote.to_lowercase().contains(query)
        || entry.note.to_lowercase().contains(query)
        || entry.cue_text.to_lowercase().contains(query)
        || annotation_source_label(entry, ui)
            .to_lowercase()
            .contains(query)
}

fn note_matches(entry: &NoteEntry, query: &str, ui: UiLang) -> bool {
    query.is_empty()
        || entry.title.to_lowercase().contains(query)
        || entry.body.to_lowercase().contains(query)
        || note_source_label(entry, ui).to_lowercase().contains(query)
}

impl AppView {
    pub(super) fn knowledge_set_filter(
        &mut self,
        tag: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(filter) = Filter::from_tag(tag) else {
            return;
        };
        self.knowledge.filter = filter;
        self.knowledge_ensure_selection(window, cx);
        cx.notify();
    }

    pub(super) fn knowledge_select_annotation(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self
            .knowledge
            .annotations
            .iter()
            .any(|entry| entry.id == id)
        {
            return;
        }
        self.learning_skills.selected = None;
        self.learning_skills.editing = false;
        self.learning_skills.confirm_delete = false;
        self.learning_skills.notice.clear();
        self.learning_skills.optimization.cancel();
        self.learning_skill_clear_occurrences();
        self.knowledge.selected = Some(Selection::Annotation(id.to_string()));
        cx.notify();
    }

    pub(super) fn knowledge_locate_annotation(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(entry) = self
            .knowledge
            .annotations
            .iter()
            .find(|entry| entry.id == id)
            .cloned()
        else {
            self.report_status(
                FeedbackKind::Error,
                self.ui_lang
                    .text("这条批注已不存在，无法定位", "Esta anotación ya no existe")
                    .into(),
            );
            cx.notify();
            return Ok(());
        };
        if entry.target_id.trim().is_empty() {
            self.report_status(
                FeedbackKind::Error,
                self.ui_lang
                    .text(
                        "这条批注缺少来源位置，无法定位",
                        "Esta anotación no tiene ubicación de origen",
                    )
                    .into(),
            );
            cx.notify();
            return Ok(());
        }
        match entry.source {
            AnnotationSource::Audio => {
                let rows = self.lib.rows(
                    "SELECT id,practice_id,audio_uri FROM listening_audios WHERE id=?",
                    &[entry.target_id.clone().into()],
                )?;
                let Some(row) = rows.first().cloned() else {
                    self.report_status(
                        FeedbackKind::Error,
                        self.ui_lang
                            .text(
                                "原音频已不在音频库中，无法定位",
                                "El audio original ya no está en la biblioteca",
                            )
                            .into(),
                    );
                    cx.notify();
                    return Ok(());
                };
                let path = PathBuf::from(text(&row, "audio_uri"));
                if !path.is_file() {
                    self.report_status(
                        FeedbackKind::Error,
                        self.ui_lang
                            .text(
                                "原音频文件已不存在，无法定位",
                                "El archivo de audio original ya no existe",
                            )
                            .into(),
                    );
                    cx.notify();
                    return Ok(());
                }
                let practice = text(&row, "practice_id");
                if !practice.trim().is_empty() {
                    self.lib.set_setting("library_group", &practice)?;
                    self.audio.practice_id = practice;
                }
                crate::domains::navigate(self, "listening".into(), true, window, cx)?;
                self.open_audio(&row);
                let start = entry.start.max(0.);
                self.audio.pending_repeat_pause = Some(true);
                self.audio.pending_repeat_position = Some(start);
                self.media.player.set("pause", "yes");
                self.media.player.command([
                    "seek".into(),
                    start.to_string(),
                    "absolute+exact".into(),
                ]);
                self.report_status(
                    FeedbackKind::Info,
                    self.ui_lang
                        .text("已定位到原音频批注位置", "Ubicado en el audio original")
                        .into(),
                );
            }
            AnnotationSource::Card => {
                let Some((kind, card_id)) = entry.target_id.split_once(':') else {
                    self.report_status(
                        FeedbackKind::Error,
                        self.ui_lang
                            .text("原闪卡引用无效，无法定位", "Referencia de tarjeta inválida")
                            .into(),
                    );
                    cx.notify();
                    return Ok(());
                };
                if !card_exists(&self.lib, kind, card_id) {
                    self.report_status(
                        FeedbackKind::Error,
                        self.ui_lang
                            .text(
                                "原闪卡已不存在，无法定位",
                                "La tarjeta original ya no existe",
                            )
                            .into(),
                    );
                    cx.notify();
                    return Ok(());
                }
                let filter = match kind {
                    "word" | "sentence" | "clip" | "video" | "ai" => kind.to_string(),
                    _ => "all".to_string(),
                };
                crate::domains::navigate(self, "flashcard".into(), true, window, cx)?;
                self.due = false;
                self.saved_only = false;
                self.card_filter = filter;
                self.pending_card_focus = Some(card_id.to_string());
                self.restore_flashcard_position = false;
                self.loads.play_pending = true;
                self.revealed = true;
                self.card_notes.open = true;
                self.refresh();
                self.report_status(
                    FeedbackKind::Info,
                    self.ui_lang
                        .text("已定位到原闪卡批注位置", "Ubicado en la tarjeta original")
                        .into(),
                );
            }
            AnnotationSource::Video => {
                let candidate_path = self
                    .lib
                    .rows(
                        "SELECT device_path FROM video_locations WHERE instance_id=?1 \
                         ORDER BY available DESC, verified DESC, updated_ms DESC LIMIT 1",
                        &[entry.target_id.clone().into()],
                    )
                    .ok()
                    .and_then(|rows| {
                        rows.first()
                            .map(|row| PathBuf::from(text(row, "device_path")))
                    })
                    .filter(|path| !path.as_os_str().is_empty())
                    .unwrap_or_else(|| PathBuf::from(&entry.target_id));
                let collection = video_library::Collection::load_read_only(&self.lib)?;
                let resolved = collection
                    .resolve_media_path(&candidate_path)
                    .or_else(|| candidate_path.is_file().then_some(candidate_path));
                let Some(path) = resolved.filter(|path| path.is_file()) else {
                    self.report_status(
                        FeedbackKind::Error,
                        self.ui_lang
                            .text(
                                "原视频已不在视频库或文件不存在，无法定位",
                                "El vídeo original ya no existe en la biblioteca",
                            )
                            .into(),
                    );
                    cx.notify();
                    return Ok(());
                };
                crate::domains::navigate(self, "video".into(), true, window, cx)?;
                if self.open_at(path, entry.start.max(0.), true) {
                    self.video.tools_open = false;
                    self.report_status(
                        FeedbackKind::Info,
                        self.ui_lang
                            .text("已定位到原视频批注位置", "Ubicado en el vídeo original")
                            .into(),
                    );
                } else {
                    self.report_status(
                        FeedbackKind::Error,
                        self.ui_lang
                            .text(
                                "无法打开原视频，请重新选择视频",
                                "No se pudo abrir el vídeo original",
                            )
                            .into(),
                    );
                }
            }
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn knowledge_select_note(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.knowledge.notes.iter().any(|entry| entry.id == id) {
            return;
        }
        self.learning_skills.selected = None;
        self.learning_skills.editing = false;
        self.learning_skills.confirm_delete = false;
        self.learning_skills.notice.clear();
        self.learning_skills.optimization.cancel();
        self.learning_skill_clear_occurrences();
        self.knowledge.selected = Some(Selection::Note(id.to_string()));
        cx.notify();
    }

    pub(super) fn knowledge_locate_note(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(entry) = self
            .knowledge
            .notes
            .iter()
            .find(|entry| entry.id == id)
            .cloned()
        else {
            self.report_status(
                FeedbackKind::Error,
                self.ui_lang
                    .text("这条笔记已不存在，无法定位", "Esta nota ya no existe")
                    .into(),
            );
            cx.notify();
            return Ok(());
        };
        if entry.target_id.trim().is_empty() {
            self.report_status(
                FeedbackKind::Error,
                self.ui_lang
                    .text(
                        "这条笔记缺少来源位置，无法定位",
                        "Esta nota no tiene ubicación de origen",
                    )
                    .into(),
            );
            cx.notify();
            return Ok(());
        }
        match entry.source {
            NoteSource::Audio => {
                let rows = self.lib.rows(
                    "SELECT id,practice_id,audio_uri,note FROM listening_audios WHERE id=?",
                    &[entry.target_id.clone().into()],
                )?;
                let Some(row) = rows.first().cloned() else {
                    self.report_status(
                        FeedbackKind::Error,
                        self.ui_lang
                            .text(
                                "原音频已不在音频库中，无法定位",
                                "El audio original ya no está en la biblioteca",
                            )
                            .into(),
                    );
                    cx.notify();
                    return Ok(());
                };
                let path = PathBuf::from(text(&row, "audio_uri"));
                if !path.is_file() {
                    self.report_status(
                        FeedbackKind::Error,
                        self.ui_lang
                            .text(
                                "原音频文件已不存在，无法定位",
                                "El archivo de audio original ya no existe",
                            )
                            .into(),
                    );
                    cx.notify();
                    return Ok(());
                }
                let practice = text(&row, "practice_id");
                if !practice.trim().is_empty() {
                    self.lib.set_setting("library_group", &practice)?;
                    self.audio.practice_id = practice;
                }
                crate::domains::navigate(self, "listening".into(), true, window, cx)?;
                self.open_audio(&row);
                self.set(crate::InputKey::AudioNote, text(&row, "note"), window, cx);
                self.audio.note_open = true;
                self.report_status(
                    FeedbackKind::Info,
                    self.ui_lang
                        .text("已定位到对应音频", "Ubicado en el audio correspondiente")
                        .into(),
                );
            }
            NoteSource::Card => {
                if !card_exists(&self.lib, &entry.target_kind, &entry.target_id) {
                    self.report_status(
                        FeedbackKind::Error,
                        self.ui_lang
                            .text(
                                "原闪卡已不存在，无法定位",
                                "La tarjeta original ya no existe",
                            )
                            .into(),
                    );
                    cx.notify();
                    return Ok(());
                }
                let filter = match entry.target_kind.as_str() {
                    "word" | "sentence" | "clip" | "video" | "ai" => entry.target_kind.clone(),
                    _ => "all".to_string(),
                };
                crate::domains::navigate(self, "flashcard".into(), true, window, cx)?;
                self.due = false;
                self.saved_only = false;
                self.card_filter = filter;
                self.pending_card_focus = Some(entry.target_id.clone());
                self.restore_flashcard_position = false;
                self.loads.play_pending = true;
                self.card_notes.open = true;
                self.refresh();
                self.report_status(
                    FeedbackKind::Info,
                    self.ui_lang
                        .text("已定位到对应闪卡", "Ubicado en la tarjeta correspondiente")
                        .into(),
                );
            }
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn knowledge_ensure_selection_after_skill_change(&mut self, cx: &mut Context<Self>) {
        if self.learning_skills.editing || self.knowledge.selected.is_some() {
            cx.notify();
            return;
        }
        let first_skill = self
            .learning_skills
            .book
            .skills()
            .first()
            .map(|skill| skill.id.clone());
        let first_annotation = self
            .knowledge
            .annotations
            .first()
            .map(|entry| entry.id.clone());
        let first_note = self.knowledge.notes.first().map(|entry| entry.id.clone());
        match self.knowledge.filter {
            Filter::All | Filter::Skill => {
                if let Some(id) = first_skill {
                    self.learning_skills.selected = Some(id.clone());
                    self.knowledge.selected = Some(Selection::Skill(id));
                } else if self.knowledge.filter == Filter::All {
                    if let Some(id) = first_annotation {
                        self.knowledge.selected = Some(Selection::Annotation(id));
                        self.learning_skill_clear_occurrences();
                    } else if let Some(id) = first_note {
                        self.knowledge.selected = Some(Selection::Note(id));
                        self.learning_skill_clear_occurrences();
                    }
                }
            }
            Filter::Annotation => {
                self.knowledge.selected = first_annotation.map(Selection::Annotation);
                self.learning_skill_clear_occurrences();
            }
            Filter::Note => {
                self.knowledge.selected = first_note.map(Selection::Note);
                self.learning_skill_clear_occurrences();
            }
        }
        cx.notify();
    }

    pub(super) fn knowledge_ensure_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.learning_skills.editing {
            return;
        }
        if matches!(
            (&self.knowledge.filter, &self.knowledge.selected),
            (Filter::All, Some(_))
                | (Filter::Skill, Some(Selection::Skill(_)))
                | (Filter::Annotation, Some(Selection::Annotation(_)))
                | (Filter::Note, Some(Selection::Note(_)))
        ) {
            return;
        }
        let first_skill = self
            .learning_skills
            .book
            .skills()
            .first()
            .map(|skill| skill.id.clone());
        let first_annotation = self
            .knowledge
            .annotations
            .first()
            .map(|entry| entry.id.clone());
        let first_note = self.knowledge.notes.first().map(|entry| entry.id.clone());
        match self.knowledge.filter {
            Filter::All => {
                if let Some(id) = first_skill {
                    self.learning_skill_select(&id, window, cx);
                } else if let Some(id) = first_annotation {
                    self.knowledge.selected = Some(Selection::Annotation(id));
                    self.learning_skills.selected = None;
                    self.learning_skill_clear_occurrences();
                } else if let Some(id) = first_note {
                    self.knowledge.selected = Some(Selection::Note(id));
                    self.learning_skills.selected = None;
                    self.learning_skill_clear_occurrences();
                } else {
                    self.knowledge.selected = None;
                    self.learning_skills.selected = None;
                    self.learning_skill_clear_occurrences();
                }
            }
            Filter::Skill => {
                if let Some(id) = first_skill {
                    self.learning_skill_select(&id, window, cx);
                } else {
                    self.knowledge.selected = None;
                    self.learning_skills.selected = None;
                    self.learning_skill_clear_occurrences();
                }
            }
            Filter::Annotation => {
                if let Some(id) = first_annotation {
                    self.knowledge.selected = Some(Selection::Annotation(id));
                } else {
                    self.knowledge.selected = None;
                }
                self.learning_skills.selected = None;
                self.learning_skill_clear_occurrences();
            }
            Filter::Note => {
                if let Some(id) = first_note {
                    self.knowledge.selected = Some(Selection::Note(id));
                } else {
                    self.knowledge.selected = None;
                }
                self.learning_skills.selected = None;
                self.learning_skill_clear_occurrences();
            }
        }
    }

    fn knowledge_annotation_detail(
        &self,
        entry: &AnnotationEntry,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let accent = design::annotation_accent(cx);
        let source = annotation_source_label(entry, ui);
        let time = if entry.end > entry.start && entry.end > 0. {
            Some(format!(
                "{} – {}",
                format_seconds(entry.start),
                format_seconds(entry.end)
            ))
        } else {
            None
        };
        let can_locate = !entry.target_id.trim().is_empty();
        let mut panel = panel(cx)
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(accent.opacity(0.14))
                                    .text_xs()
                                    .text_color(accent)
                                    .child(ui.text("批注", "Anotación")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(source),
                            )
                            .when_some(time, |row, time| {
                                row.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(time),
                                )
                            }),
                    )
                    .when(can_locate, |row| {
                        row.child(
                            self.button(
                                "knowledge-locate-annotation",
                                ui.text("定位到原处", "Ir al origen"),
                                Action::Skill(crate::domains::skills::Command::LocateAnnotation(
                                    entry.id.clone(),
                                )),
                                cx,
                            )
                            .primary(),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .border_l_2()
                    .border_color(accent)
                    .pl_3()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text("原文", "Original")),
                    )
                    .child(div().text_sm().font_semibold().whitespace_normal().child(
                        learning_skill_ui::selectable_plain_text(
                            format!("knowledge-ann-{}-quote", entry.id),
                            &entry.quote,
                        ),
                    )),
            );
        if !entry.cue_text.is_empty() && entry.cue_text != entry.quote {
            panel = panel.child(
                div()
                    .text_xs()
                    .whitespace_normal()
                    .text_color(cx.theme().muted_foreground)
                    .child(learning_skill_ui::selectable_plain_text(
                        format!("knowledge-ann-{}-cue", entry.id),
                        &entry.cue_text,
                    )),
            );
        }
        panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text("批注内容", "Contenido de la anotación")),
                    )
                    .child(if entry.note.is_empty() {
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("—")
                            .into_any_element()
                    } else {
                        div()
                            .text_sm()
                            .whitespace_normal()
                            .child(learning_skill_ui::selectable_plain_text(
                                format!("knowledge-ann-{}-note", entry.id),
                                &entry.note,
                            ))
                            .into_any_element()
                    }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                    "这条批注保留在原始材料中，可在对应音频、视频或闪卡里继续编辑或删除。",
                    "Esta anotación permanece en su material original; edítala o elimínala allí.",
                )),
            )
            .into_any_element()
    }

    fn knowledge_note_detail(&self, entry: &NoteEntry, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let primary = cx.theme().primary;
        let source = note_source_label(entry, ui);
        let can_locate = !entry.target_id.trim().is_empty();
        panel(cx)
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(primary.opacity(0.14))
                                    .text_xs()
                                    .text_color(primary)
                                    .child(ui.text("笔记", "Nota")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(source),
                            ),
                    )
                    .when(can_locate, |row| {
                        row.child(
                            self.button(
                                "knowledge-locate-note",
                                ui.text("定位到原处", "Ir al origen"),
                                Action::Skill(crate::domains::skills::Command::LocateNote(
                                    entry.id.clone(),
                                )),
                                cx,
                            )
                            .primary(),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_xl().font_semibold().child(
                        learning_skill_ui::selectable_plain_text(
                            format!("knowledge-note-{}-title", entry.id),
                            &note_title(entry, ui),
                        ),
                    ))
                    .when(!entry.when.is_empty(), |view| {
                        view.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(entry.when.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text("内容", "Contenido")),
                    )
                    .child(div().text_sm().whitespace_normal().child(
                        learning_skill_ui::selectable_plain_text(
                            format!("knowledge-note-{}-body", entry.id),
                            &entry.body,
                        ),
                    )),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "这条笔记保留在对应卡片或音频中，可在原处继续编辑。",
                        "Esta nota permanece en su tarjeta o audio; edítala allí.",
                    )),
            )
            .into_any_element()
    }

    #[cfg(debug_assertions)]
    pub(super) fn knowledge_probe_counts(&self, cx: &Context<Self>) -> (usize, usize, usize) {
        let ui = self.ui_lang;
        let query = self.value(InputKey::SkillSearch, cx).trim().to_lowercase();
        let skills = self
            .learning_skills
            .book
            .skills()
            .iter()
            .filter(|skill| skill_matches(skill, &query))
            .count();
        let annotations = self
            .knowledge
            .annotations
            .iter()
            .filter(|entry| annotation_matches(entry, &query, ui))
            .count();
        let notes = self
            .knowledge
            .notes
            .iter()
            .filter(|entry| note_matches(entry, &query, ui))
            .count();
        (skills, annotations, notes)
    }

    pub(super) fn knowledge_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let query = self.value(InputKey::SkillSearch, cx).trim().to_lowercase();
        let filter = self.knowledge.filter;
        let selected = self.knowledge.selected.clone();
        let editing = self.learning_skills.editing;
        let confirm_delete = self.learning_skills.confirm_delete;
        let error = self.learning_skills.error.clone();
        let knowledge_error = self.knowledge.error.clone();
        let notice = self.learning_skills.notice.clone();

        let skill_total = self.learning_skills.book.skills().len();
        let annotation_total = self.knowledge.annotations.len();
        let note_total = self.knowledge.notes.len();
        let skills = self
            .learning_skills
            .book
            .skills()
            .iter()
            .filter(|skill| skill_matches(skill, &query))
            .cloned()
            .collect::<Vec<_>>();
        let annotations = self
            .knowledge
            .annotations
            .iter()
            .filter(|entry| annotation_matches(entry, &query, ui))
            .cloned()
            .collect::<Vec<_>>();
        let notes = self
            .knowledge
            .notes
            .iter()
            .filter(|entry| note_matches(entry, &query, ui))
            .cloned()
            .collect::<Vec<_>>();

        let header = panel(cx)
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .flex_wrap()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_semibold()
                                    .child(ui.text("知识库", "Base de conocimiento")),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(ui.text(
                                        "集中查看 Skill、批注和笔记；Skill 可继续在材料中命中，批注与笔记保留在各自来源。",
                                        "Revisa Skills, anotaciones y notas en un solo lugar; las Skills siguen apareciendo en tus materiales.",
                                    )),
                            ),
                    )
                    .when(matches!(filter, Filter::All | Filter::Skill), |row| {
                        row.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .flex_wrap()
                                .child(
                                    self.button(
                                        "skill-extract",
                                        ui.text("从资料提炼", "Extraer de materiales"),
                                        Action::Skill(
                                            crate::domains::skills::Command::StartMaterials,
                                        ),
                                        cx,
                                    )
                                    .primary(),
                                )
                                .child(self.button(
                                    "skill-new",
                                    ui.text("新建 Skill", "Nueva Skill"),
                                    Action::Skill(crate::domains::skills::Command::New),
                                    cx,
                                ))
                                .child(
                                    self.button(
                                        "skill-rules-toggle",
                                        if self.learning_skills.rules_open {
                                            ui.text("规则与范例 ▴", "Reglas y ejemplos ▴")
                                        } else {
                                            ui.text("规则与范例 ▾", "Reglas y ejemplos ▾")
                                        },
                                        Action::Skill(
                                            crate::domains::skills::Command::ToggleKnowledgeRules,
                                        ),
                                        cx,
                                    )
                                    .selected(self.learning_skills.rules_open),
                                )
                                .child(self.button(
                                    "skill-open-markdown",
                                    ui.text("打开 Markdown", "Abrir Markdown"),
                                    Action::Skill(
                                        crate::domains::skills::Command::OpenMarkdown,
                                    ),
                                    cx,
                                )),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(260.))
                            .max_w(px(560.))
                            .child(Input::new(&self.inputs[InputKey::SkillSearch])),
                    )
                    .child(self.button(
                        "knowledge-filter-all",
                        match ui {
                            UiLang::Zh => format!("全部 ({})", skill_total + annotation_total + note_total),
                            UiLang::Es => format!("Todo ({})", skill_total + annotation_total + note_total),
                        },
                        Action::Skill(crate::domains::skills::Command::Filter("all".into())),
                        cx,
                    )
                    .outline()
                    .selected(filter == Filter::All))
                    .child(self.button(
                        "knowledge-filter-skill",
                        match ui {
                            UiLang::Zh => format!("Skill ({skill_total})"),
                            UiLang::Es => format!("Skill ({skill_total})"),
                        },
                        Action::Skill(crate::domains::skills::Command::Filter("skill".into())),
                        cx,
                    )
                    .outline()
                    .selected(filter == Filter::Skill))
                    .child(self.button(
                        "knowledge-filter-annotation",
                        match ui {
                            UiLang::Zh => format!("批注 ({annotation_total})"),
                            UiLang::Es => format!("Anotaciones ({annotation_total})"),
                        },
                        Action::Skill(crate::domains::skills::Command::Filter(
                            "annotation".into(),
                        )),
                        cx,
                    )
                    .outline()
                    .selected(filter == Filter::Annotation))
                    .child(self.button(
                        "knowledge-filter-note",
                        match ui {
                            UiLang::Zh => format!("笔记 ({note_total})"),
                            UiLang::Es => format!("Notas ({note_total})"),
                        },
                        Action::Skill(crate::domains::skills::Command::Filter("note".into())),
                        cx,
                    )
                    .outline()
                    .selected(filter == Filter::Note)),
            );

        let skill_accent = design::skill_accent(cx);
        let annotation_accent = design::annotation_accent(cx);
        let note_accent = cx.theme().primary;
        let mut list = div().flex().flex_col().gap_1().w_full();
        let mut visible = 0usize;
        if matches!(filter, Filter::All | Filter::Skill) {
            for skill in &skills {
                visible += 1;
                let id = skill.id.clone();
                let is_selected = selected == Some(Selection::Skill(skill.id.clone()));
                let is_exemplar = self.learning_skills.is_exemplar(&skill.id);
                list = list.child(
                    div()
                        .id(SharedString::from(format!("skill-row-{id}")))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .cursor_pointer()
                        .when(is_selected, |row| row.bg(cx.theme().muted))
                        .hover(|row| row.bg(cx.theme().accent))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(div().min_w_0().truncate().text_sm().font_semibold().child(
                                    if skill.title.is_empty() {
                                        ui.text("未命名", "Sin título").to_string()
                                    } else {
                                        skill.title.clone()
                                    },
                                ))
                                .when(!skill.enabled, |row| {
                                    row.child(
                                        div()
                                            .flex_none()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(ui.text("已暂停", "Pausada")),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(skill_accent.opacity(0.14))
                                        .text_xs()
                                        .text_color(skill_accent)
                                        .child("Skill"),
                                )
                                .when(is_exemplar, |row| {
                                    row.child(
                                        div()
                                            .flex_none()
                                            .text_xs()
                                            .text_color(skill_accent)
                                            .child(ui.text("★ 范例", "★ Ejemplo")),
                                    )
                                })
                                .when(!skill.patterns.is_empty(), |row| {
                                    row.child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(skill.patterns.join(" · ")),
                                    )
                                }),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.handle(
                                Action::Skill(crate::domains::skills::Command::Select(id.clone())),
                                window,
                                cx,
                            );
                        })),
                );
            }
        }
        if matches!(filter, Filter::All | Filter::Annotation) {
            for entry in &annotations {
                visible += 1;
                let id = entry.id.clone();
                let is_selected = selected == Some(Selection::Annotation(entry.id.clone()));
                let title = if !entry.quote.is_empty() {
                    entry.quote.clone()
                } else {
                    compact(&entry.note, 40)
                };
                let source = annotation_source_label(entry, ui);
                list = list.child(
                    div()
                        .id(SharedString::from(format!("knowledge-row-annotation-{id}")))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .cursor_pointer()
                        .when(is_selected, |row| row.bg(cx.theme().muted))
                        .hover(|row| row.bg(cx.theme().accent))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_semibold()
                                .child(title),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(annotation_accent.opacity(0.14))
                                        .text_xs()
                                        .text_color(annotation_accent)
                                        .child(ui.text("批注", "Anotación")),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(if entry.note.is_empty() {
                                            source.clone()
                                        } else {
                                            compact(&entry.note, 44)
                                        }),
                                ),
                        )
                        .when(!entry.note.is_empty(), |row| {
                            row.child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(source),
                            )
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.handle(
                                Action::Skill(crate::domains::skills::Command::SelectAnnotation(
                                    id.clone(),
                                )),
                                window,
                                cx,
                            );
                        })),
                );
            }
        }
        if matches!(filter, Filter::All | Filter::Note) {
            for entry in &notes {
                visible += 1;
                let id = entry.id.clone();
                let is_selected = selected == Some(Selection::Note(entry.id.clone()));
                let source = note_source_label(entry, ui);
                list = list.child(
                    div()
                        .id(SharedString::from(format!("knowledge-row-note-{id}")))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .cursor_pointer()
                        .when(is_selected, |row| row.bg(cx.theme().muted))
                        .hover(|row| row.bg(cx.theme().accent))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_semibold()
                                .child(note_title(entry, ui)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(note_accent.opacity(0.14))
                                        .text_xs()
                                        .text_color(note_accent)
                                        .child(ui.text("笔记", "Nota")),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(compact(&entry.body, 44)),
                                ),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(source),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.handle(
                                Action::Skill(crate::domains::skills::Command::SelectNote(
                                    id.clone(),
                                )),
                                window,
                                cx,
                            );
                        })),
                );
            }
        }
        if visible == 0 {
            let message = if !query.is_empty() {
                ui.text(
                    "没有匹配的 Skill、批注或笔记。",
                    "No hay Skills, anotaciones ni notas coincidentes.",
                )
                .to_string()
            } else {
                match filter {
                    Filter::All => ui.text("知识库还是空的。可以从资料提炼 Skill、在原文添加批注，或记录笔记。", "La base de conocimiento está vacía. Extrae Skills, añade anotaciones o escribe notas.").to_string(),
                    Filter::Skill => ui.text("还没有 Skill。点击「新建 Skill」开始。", "Aún no hay Skills. Pulsa «Nueva Skill».").to_string(),
                    Filter::Annotation => ui.text("还没有批注。在音频、视频或闪卡中划选文字即可添加批注。", "Aún no hay anotaciones. Selecciona texto en audio, vídeo o tarjetas para añadir una.").to_string(),
                    Filter::Note => ui.text("还没有笔记。可在闪卡或音频中记录笔记。", "Aún no hay notas. Escribe una en tarjetas o audio.").to_string(),
                }
            };
            list = list.child(
                div()
                    .p_4()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(message),
            );
        }

        let left = panel(cx)
            .w(px(300.))
            .flex_none()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_semibold()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{} · {}",
                        ui.text("当前列表", "Lista actual"),
                        visible
                    )),
            )
            .child(
                div()
                    .id("knowledge-list")
                    .max_h(px(560.))
                    .overflow_y_scroll()
                    .child(list),
            );

        let detail = if editing {
            self.learning_skill_editor(window, cx)
        } else {
            match &selected {
                Some(Selection::Skill(id)) => self
                    .learning_skills
                    .book
                    .skills()
                    .iter()
                    .find(|skill| &skill.id == id)
                    .cloned()
                    .map(|skill| self.learning_skill_detail(&skill, confirm_delete, cx))
                    .unwrap_or_else(|| {
                        panel(cx)
                            .child(ui.text("Skill 不存在。", "La Skill no existe."))
                            .into_any_element()
                    }),
                Some(Selection::Annotation(id)) => self
                    .knowledge
                    .annotations
                    .iter()
                    .find(|entry| &entry.id == id)
                    .map(|entry| self.knowledge_annotation_detail(entry, cx))
                    .unwrap_or_else(|| {
                        panel(cx)
                            .child(ui.text("批注不存在。", "La anotación no existe."))
                            .into_any_element()
                    }),
                Some(Selection::Note(id)) => self
                    .knowledge
                    .notes
                    .iter()
                    .find(|entry| &entry.id == id)
                    .map(|entry| self.knowledge_note_detail(entry, cx))
                    .unwrap_or_else(|| {
                        panel(cx)
                            .child(ui.text("笔记不存在。", "La nota no existe."))
                            .into_any_element()
                    }),
                None => panel(cx)
                    .items_center()
                    .p_8()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "从左侧选择一个 Skill、批注或笔记。",
                        "Elige una Skill, anotación o nota a la izquierda.",
                    ))
                    .into_any_element(),
            }
        };

        let mut page = div().flex().flex_col().gap_4().child(header);
        if self.learning_skills.rules_open && matches!(filter, Filter::All | Filter::Skill) {
            page = page.child(self.learning_skill_rules_drawer(cx));
        }
        page = page.child(
            div()
                .flex()
                .items_start()
                .gap_4()
                .child(left)
                .child(div().flex_1().min_w_0().child(detail)),
        );
        if !error.is_empty() {
            page = page.child(
                panel(cx)
                    .text_color(cx.theme().danger)
                    .child(format!("Markdown 读取失败：{error}")),
            );
        }
        if !knowledge_error.is_empty() {
            page = page.child(
                panel(cx)
                    .text_color(cx.theme().danger)
                    .child(knowledge_error),
            );
        }
        if !notice.is_empty() {
            page = page.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(notice),
            );
        }
        page.into_any_element()
    }
}
