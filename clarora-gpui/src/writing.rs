//! Saved writing drafts and immutable AI review snapshots.
use crate::{
    ai,
    data::{Library, id},
    process::Cancel,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs,
    io::Read,
    ops::Range,
    path::Path,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

pub const MAX_TITLE_CHARS: usize = 256;
pub const MAX_PROMPT_CHARS: usize = 30_000;
pub const MAX_ANSWER_CHARS: usize = 60_000;
pub const MAX_MINIMUM_WORDS: usize = MAX_ANSWER_CHARS.div_ceil(2);
const MAX_TAGS: usize = 12;
const MAX_TAG_CHARS: usize = 40;

/// Validate and normalize a UTF-8 `.txt` or `.md` draft file for both writing
/// and speaking answer editors.
pub fn read_draft_file(path: &Path) -> Result<String> {
    let supported = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("txt") || ext.eq_ignore_ascii_case("md"));
    ensure!(
        supported && path.is_file(),
        "请选择 UTF-8 编码的 .txt 或 .md 文件"
    );
    let max_bytes = MAX_ANSWER_CHARS * 4 + 3;
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take((max_bytes + 1) as u64)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= max_bytes, "草稿文件过大");
    let text = String::from_utf8(bytes).context("草稿文件需要使用 UTF-8 编码")?;
    let text = text
        .strip_prefix('\u{feff}')
        .unwrap_or(&text)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    ensure!(!text.trim().is_empty(), "草稿文件没有文字");
    ensure!(!text.contains('\0'), "草稿文件含有非文本内容");
    ensure!(
        text.chars().count() <= MAX_ANSWER_CHARS,
        "作答草稿最多 {MAX_ANSWER_CHARS} 字符"
    );
    Ok(text)
}

/// Append imported text to an existing draft (separated by a blank line when
/// non-empty) while enforcing the shared answer character cap.
pub fn append_draft_text(existing: &str, incoming: &str) -> Result<String> {
    let mut combined = existing.to_owned();
    if !combined.is_empty() {
        combined.push_str("\n\n");
    }
    combined.push_str(incoming);
    ensure!(
        combined.chars().count() <= MAX_ANSWER_CHARS,
        "作答草稿最多 {MAX_ANSWER_CHARS} 字符"
    );
    Ok(combined)
}

/// Count answer words without treating standalone punctuation as words.
pub fn answer_word_count(text: &str) -> usize {
    let mut chars = text.chars().peekable();
    let mut count = 0;
    let mut in_word = false;
    let mut previous_digit = false;
    while let Some(ch) = chars.next() {
        if ch.is_alphanumeric() {
            if !in_word {
                count += 1;
            }
            in_word = true;
        } else {
            in_word = in_word
                && chars.peek().is_some_and(|next| match ch {
                    '\'' | '’' | '-' | '‐' | '‑' => next.is_alphanumeric(),
                    '.' | ',' => previous_digit && next.is_ascii_digit(),
                    _ => false,
                });
        }
        previous_digit = ch.is_ascii_digit();
    }
    count
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    pub id: String,
    pub prompt: String,
    #[serde(default)]
    pub prompt_markdown: bool,
    pub answer: String,
    pub feedback: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum_words: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edits: Option<Vec<Revision>>,
    /// Non-secret model setting captured when this request was submitted.
    pub model: String,
    pub created_at: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewMode {
    Overview,
    LineEdits,
}

impl ReviewMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Overview => "综合批改",
            Self::LineEdits => "逐处修改",
        }
    }
}

#[derive(Clone, Copy)]
pub enum ReviewSubject {
    Writing,
    Speaking,
}

impl ReviewSubject {
    fn label(self) -> &'static str {
        match self {
            Self::Writing => "写作",
            Self::Speaking => "口语",
        }
    }
}

pub(crate) struct ReviewSubmission<'a> {
    pub subject: ReviewSubject,
    pub prompt: &'a str,
    pub prompt_markdown: bool,
    pub answer: &'a str,
    pub minimum_words: Option<usize>,
    pub mode: ReviewMode,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revision {
    pub original: String,
    pub replacement: String,
    pub reason: String,
}

#[derive(Deserialize)]
struct RevisionReply {
    summary: String,
    edits: Vec<Revision>,
}

impl Review {
    pub fn mode(&self) -> ReviewMode {
        if self.edits.is_some() {
            ReviewMode::LineEdits
        } else {
            ReviewMode::Overview
        }
    }

    pub fn revision_preview(&self) -> Result<Option<String>> {
        self.edits
            .as_deref()
            .map(|edits| revision_preview(&self.answer, edits))
            .transpose()
    }

    pub fn revision_annotations(&self) -> Result<Vec<(Range<usize>, &Revision)>> {
        locate_revisions(&self.answer, self.edits.as_deref().unwrap_or_default())
    }

    pub fn follow_up_context(&self) -> Result<String> {
        self.follow_up_context_for(ReviewSubject::Writing)
    }

    pub fn follow_up_context_for(&self, subject: ReviewSubject) -> Result<String> {
        let mut context = format!(
            "【{}批改 · {}】\n\n【提交的题目】\n{}\n\n【提交的作答】\n{}\n\n【批改意见】\n{}",
            subject.label(),
            self.mode().label(),
            self.prompt,
            self.answer,
            self.feedback,
        );
        if self.edits.is_some() {
            let annotations = self.revision_annotations()?;
            if annotations.is_empty() {
                context.push_str("\n\n本次没有建议修改的位置。");
            }
            for (index, (_, edit)) in annotations.into_iter().enumerate() {
                let replacement = if edit.replacement.is_empty() {
                    "（删除此处）"
                } else {
                    &edit.replacement
                };
                context.push_str(&format!(
                    "\n\n{}. 原文：{}\n建议：{}\n原因：{}",
                    index + 1,
                    edit.original,
                    replacement,
                    edit.reason
                ));
            }
        }
        if let Some(minimum) = self.minimum_words {
            let actual = answer_word_count(&self.answer);
            context.push_str(&format!(
                "\n\n【词数要求】目标 {minimum} 词，实际 {actual} 词{}",
                if actual < minimum {
                    format!("，还差 {} 词。请继续指导如何扩充内容。", minimum - actual)
                } else {
                    "，已达标。".into()
                }
            ));
        }
        Ok(context)
    }
}

fn locate_revisions<'a>(
    answer: &str,
    edits: &'a [Revision],
) -> Result<Vec<(Range<usize>, &'a Revision)>> {
    ensure!(edits.len() <= 80, "模型返回的修改超过 80 处");
    let mut located = Vec::with_capacity(edits.len());
    for edit in edits {
        let first = edit
            .original
            .chars()
            .next()
            .context("模型返回了空的原文片段")?;
        ensure!(
            !edit.original.trim().is_empty() && edit.original != edit.replacement,
            "模型返回了无效的修改片段"
        );
        let start = answer
            .find(&edit.original)
            .context("有建议无法定位到提交原文，请重新批改")?;
        ensure!(
            !answer[start + first.len_utf8()..].contains(&edit.original),
            "有建议匹配到多处原文，请重新批改"
        );
        located.push((start..start + edit.original.len(), edit));
    }
    located.sort_unstable_by_key(|(range, _)| range.start);
    ensure!(
        located
            .windows(2)
            .all(|pair| pair[0].0.end <= pair[1].0.start),
        "模型返回的修改范围相互重叠，请重新批改"
    );
    Ok(located)
}

fn revision_preview(answer: &str, edits: &[Revision]) -> Result<String> {
    let mut preview = String::with_capacity(answer.len());
    let mut cursor = 0;
    for (range, edit) in locate_revisions(answer, edits)? {
        preview.push_str(&answer[cursor..range.start]);
        preview.push_str(&edit.replacement);
        cursor = range.end;
    }
    preview.push_str(&answer[cursor..]);
    ensure!(
        preview.chars().count() <= MAX_ANSWER_CHARS,
        "建议稿超过作答长度上限"
    );
    Ok(preview)
}

fn revision_tokens(text: &str) -> Vec<(usize, &str)> {
    let class = |ch: char| {
        if ch.is_alphanumeric() || matches!(ch, '\'' | '’') {
            1
        } else if ch.is_whitespace() {
            2
        } else {
            0
        }
    };
    let mut tokens = Vec::new();
    let mut start = 0;
    let mut previous = 0;
    for (index, ch) in text.char_indices() {
        let current = class(ch);
        if index > 0 && (current == 0 || current != previous) {
            tokens.push((start, &text[start..index]));
            start = index;
        }
        previous = current;
    }
    if !text.is_empty() {
        tokens.push((start, &text[start..]));
    }
    tokens
}

/// Find changed spans inside one quoted edit, keeping equal words as anchors.
pub fn revision_changes<'a>(original: &str, replacement: &'a str) -> Vec<(Range<usize>, &'a str)> {
    let old = revision_tokens(original);
    let new = revision_tokens(replacement);
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a.1 == b.1).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a.1 == b.1)
        .count();
    let old_end = old.len() - suffix;
    let new_end = new.len() - suffix;
    let before = &old[prefix..old_end];
    let after = &new[prefix..new_end];
    let mut anchors = Vec::new();
    let columns = after.len() + 1;
    let cells = (before.len() + 1).saturating_mul(columns);
    // For unusually large rewrites, mark the middle as one change instead of allocating a large table.
    if cells <= 65_536 {
        let mut lengths = vec![0u16; cells];
        for i in (0..before.len()).rev() {
            for j in (0..after.len()).rev() {
                lengths[i * columns + j] = if before[i].1 == after[j].1 {
                    1 + lengths[(i + 1) * columns + j + 1]
                } else {
                    lengths[(i + 1) * columns + j].max(lengths[i * columns + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < before.len() && j < after.len() {
            if before[i].1 == after[j].1 {
                anchors.push((prefix + i, prefix + j));
                i += 1;
                j += 1;
            } else if lengths[(i + 1) * columns + j] >= lengths[i * columns + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    anchors.push((old_end, new_end));
    let old_offset = |index| old.get(index).map_or(original.len(), |(start, _)| *start);
    let new_offset = |index| {
        new.get(index)
            .map_or(replacement.len(), |(start, _)| *start)
    };
    let (mut left, mut right) = (prefix, prefix);
    let mut changes = Vec::new();
    for (i, j) in anchors {
        let range = old_offset(left)..old_offset(i);
        let inserted = &replacement[new_offset(right)..new_offset(j)];
        if &original[range.clone()] != inserted {
            changes.push((range, inserted));
        }
        left = i + 1;
        right = j + 1;
    }
    changes
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    pub title: String,
    pub prompt: String,
    #[serde(default)]
    pub prompt_markdown: bool,
    pub answer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum_words: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub reviews: Vec<Review>,
}

impl Entry {
    pub fn draft() -> Self {
        let time = timestamp();
        Self {
            id: id(),
            group_id: None,
            title: String::new(),
            prompt: String::new(),
            prompt_markdown: false,
            answer: String::new(),
            minimum_words: None,
            tags: Vec::new(),
            created_at: time.clone(),
            updated_at: time,
            reviews: Vec::new(),
        }
    }

    pub fn has_content(&self) -> bool {
        [&self.title, &self.prompt, &self.answer]
            .into_iter()
            .any(|value| !value.trim().is_empty())
    }
}

pub use crate::practice_groups::Group;

pub fn list_groups(lib: &Library) -> Result<Vec<Group>> {
    crate::practice_groups::list(lib, "writing_group")
}

pub fn create_group(lib: &Library, name: &str) -> Result<Group> {
    crate::practice_groups::create(lib, "writing_group", name)
}

pub fn rename_group(lib: &Library, group_id: &str, name: &str) -> Result<Group> {
    crate::practice_groups::rename(lib, "writing_group", group_id, name)
}

fn validate_new_tag(existing: &[String], tag: &str) -> Result<()> {
    ensure!(
        existing.len() < MAX_TAGS,
        "每篇写作最多添加 {MAX_TAGS} 个标签"
    );
    ensure!(
        !tag.is_empty() && tag == tag.trim() && !tag.chars().any(char::is_control),
        "请输入单行标签名称"
    );
    ensure!(
        tag.chars().count() <= MAX_TAG_CHARS,
        "标签最多 {MAX_TAG_CHARS} 个字符"
    );
    ensure!(
        !existing
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(tag)),
        "这篇写作已有这个标签"
    );
    Ok(())
}

pub fn add_tag(tags: &mut Vec<String>, name: &str) -> Result<()> {
    let tag = name.trim();
    validate_new_tag(tags, tag)?;
    tags.push(tag.to_owned());
    Ok(())
}

fn timestamp() -> String {
    chrono::Utc::now()
        .format("%Y-%m-%d %H:%M:%S%.9f")
        .to_string()
}

pub(crate) fn check_cancel(cancel: &Cancel) -> Result<()> {
    ensure!(!cancel.load(Ordering::SeqCst), "已取消");
    Ok(())
}

fn validate_draft(entry: &Entry) -> Result<()> {
    ensure!(
        !entry.id.is_empty() && entry.id.len() <= 128,
        "写作记录标识无效"
    );
    for (value, limit, label) in [
        (&entry.title, MAX_TITLE_CHARS, "写作标题"),
        (&entry.prompt, MAX_PROMPT_CHARS, "写作题目"),
        (&entry.answer, MAX_ANSWER_CHARS, "写作作答"),
    ] {
        ensure!(
            value.chars().count() <= limit,
            "{label}超过 {limit} 字符，请缩短后保存；原文未截断"
        );
    }
    ensure!(
        entry.has_content(),
        "请先填写写作标题、题目或作答，再保存草稿"
    );
    ensure!(
        entry
            .minimum_words
            .is_none_or(|count| (1..=MAX_MINIMUM_WORDS).contains(&count)),
        "最低词数须为 1 到 {MAX_MINIMUM_WORDS} 的整数"
    );
    for (index, tag) in entry.tags.iter().enumerate() {
        validate_new_tag(&entry.tags[..index], tag)?;
    }
    Ok(())
}

fn decode(key: &str, payload: &str) -> Result<Entry> {
    let entry: Entry =
        serde_json::from_str(payload).with_context(|| format!("无法读取写作记录（{key}）"))?;
    ensure!(entry.id == key, "写作记录标识不一致（{key}）");
    Ok(entry)
}

fn record(db: &Connection, key: &str) -> Result<Option<(String, String)>> {
    Ok(db
        .query_row(
            "SELECT kind,payload FROM ai_records WHERE id=?",
            [key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

pub fn list(lib: &Library) -> Result<Vec<Entry>> {
    let db = lib.db()?;
    let mut query = db.prepare("SELECT id,payload FROM ai_records WHERE kind='writing'")?;
    let records = query
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut entries = records
        .into_iter()
        .map(|(key, payload)| decode(&key, &payload))
        .collect::<Result<Vec<_>>>()?;
    entries.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(a.id.cmp(&b.id)));
    Ok(entries)
}

pub fn get(lib: &Library, key: &str) -> Result<Option<Entry>> {
    let Some((kind, payload)) = record(&lib.db()?, key)? else {
        return Ok(None);
    };
    if kind != "writing" {
        return Ok(None);
    }
    Ok(Some(decode(key, &payload)?))
}

/// Save draft fields only. A stale editor cannot overwrite review history.
pub fn save(lib: &Library, entry: &Entry) -> Result<Entry> {
    validate_draft(entry)?;
    let mut db = lib.db()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let previous = if let Some((kind, payload)) = record(&tx, &entry.id)? {
        ensure!(kind == "writing", "写作记录标识与其他资料冲突，请新建写作");
        Some(decode(&entry.id, &payload)?)
    } else {
        None
    };
    if let Some(group_id) = &entry.group_id
        && previous.as_ref().and_then(|entry| entry.group_id.as_ref()) != Some(group_id)
    {
        ensure!(
            tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM ai_records WHERE id=? AND kind='writing_group')",
                [group_id],
                |row| row.get::<_, bool>(0)
            )?,
            "目标写作分组不存在，请刷新列表"
        );
    }
    if let Some(previous) = &previous
        && previous.title == entry.title
        && previous.prompt == entry.prompt
        && previous.prompt_markdown == entry.prompt_markdown
        && previous.answer == entry.answer
        && previous.minimum_words == entry.minimum_words
        && previous.tags == entry.tags
        && previous.group_id == entry.group_id
    {
        return Ok(previous.clone());
    }
    let time = timestamp();
    let saved = Entry {
        id: entry.id.clone(),
        group_id: entry.group_id.clone(),
        title: entry.title.clone(),
        prompt: entry.prompt.clone(),
        prompt_markdown: entry.prompt_markdown,
        answer: entry.answer.clone(),
        minimum_words: entry.minimum_words,
        tags: entry.tags.clone(),
        created_at: previous
            .as_ref()
            .map(|previous| previous.created_at.clone())
            .unwrap_or_else(|| time.clone()),
        updated_at: time,
        reviews: previous
            .map(|previous| previous.reviews)
            .unwrap_or_default(),
    };
    tx.execute(
        "INSERT INTO ai_records(id,kind,payload,created_at) VALUES(?,'writing',?,?) ON CONFLICT(id) DO UPDATE SET payload=excluded.payload",
        params![saved.id, serde_json::to_string(&saved)?, saved.created_at],
    )?;
    tx.commit()?;
    Ok(saved)
}

pub fn delete(lib: &Library, key: &str) -> Result<()> {
    lib.db()?.execute(
        "DELETE FROM ai_records WHERE id=? AND kind='writing'",
        [key],
    )?;
    Ok(())
}

pub(crate) fn review_transaction<'a>(
    db: &'a Connection,
    cancel: &Cancel,
) -> Result<Transaction<'a>> {
    // A short SQLite busy wait also lets cancellation interrupt writer contention.
    db.busy_timeout(Duration::from_millis(50))?;
    let waiting = Instant::now();
    loop {
        check_cancel(cancel)?;
        match Transaction::new_unchecked(db, TransactionBehavior::Immediate) {
            Ok(tx) => return Ok(tx),
            Err(error) => {
                check_cancel(cancel)?;
                if error.sqlite_error_code() != Some(rusqlite::ErrorCode::DatabaseBusy)
                    || waiting.elapsed() >= Duration::from_secs(10)
                {
                    return Err(error.into());
                }
            }
        }
    }
}

/// Read the currently saved draft, then review that snapshot on the caller's worker thread.
pub fn review(
    lib: &Library,
    key: &str,
    cancel: &Cancel,
    progress: impl FnMut(ai::ChatReply),
) -> Result<Review> {
    check_cancel(cancel)?;
    let snapshot = get(lib, key)?.context("写作记录已删除或不存在，请先保存草稿")?;
    review_snapshot(lib, &snapshot, cancel, progress)
}

/// Review an explicitly captured submission, even if autosave updates the draft before this starts.
/// The saved entry must still represent the same article; history is appended to its latest draft.
pub fn review_snapshot(
    lib: &Library,
    snapshot: &Entry,
    cancel: &Cancel,
    progress: impl FnMut(ai::ChatReply),
) -> Result<Review> {
    review_snapshot_with_mode(lib, snapshot, ReviewMode::Overview, cancel, progress)
}

pub fn review_snapshot_with_mode(
    lib: &Library,
    snapshot: &Entry,
    mode: ReviewMode,
    cancel: &Cancel,
    progress: impl FnMut(ai::ChatReply),
) -> Result<Review> {
    check_cancel(cancel)?;
    validate_draft(snapshot)?;
    let key = &snapshot.id;
    let current = get(lib, key)?.context("写作记录已删除或不存在，请先保存草稿")?;
    ensure!(
        current.created_at == snapshot.created_at,
        "写作记录已被替换，本次批改未发送"
    );
    ensure!(!snapshot.prompt.trim().is_empty(), "请先填写并保存写作题目");
    ensure!(!snapshot.answer.trim().is_empty(), "请先填写并保存作答");
    let review = request_review(
        lib,
        ReviewSubmission {
            subject: ReviewSubject::Writing,
            prompt: &snapshot.prompt,
            prompt_markdown: snapshot.prompt_markdown,
            answer: &snapshot.answer,
            minimum_words: snapshot.minimum_words,
            mode,
        },
        cancel,
        progress,
    )?;

    let db = lib.db()?;
    let tx = review_transaction(&db, cancel)?;
    check_cancel(cancel)?;
    let (kind, payload) = record(&tx, key)?.context("写作已删除，本次批改未保存")?;
    ensure!(kind == "writing", "写作已删除，本次批改未保存");
    let mut current = decode(key, &payload)?;
    ensure!(
        current.created_at == snapshot.created_at,
        "写作记录已被替换，本次批改未保存"
    );
    current.reviews.push(review.clone());
    current.updated_at = timestamp();
    let changed = tx.execute(
        "UPDATE ai_records SET payload=? WHERE id=? AND kind='writing'",
        params![serde_json::to_string(&current)?, key],
    )?;
    ensure!(changed == 1, "写作已删除，本次批改未保存");
    // A cancellation before commit rolls back; once committed, report actual success.
    check_cancel(cancel)?;
    tx.commit()?;
    Ok(review)
}

pub(crate) fn request_review(
    lib: &Library,
    submission: ReviewSubmission<'_>,
    cancel: &Cancel,
    progress: impl FnMut(ai::ChatReply),
) -> Result<Review> {
    check_cancel(cancel)?;
    let chatgpt = crate::chatgpt::snapshot(lib)?;
    let model = if chatgpt.enabled {
        chatgpt
            .current()
            .map(|p| format!("ChatGPT/{}", p.model))
            .unwrap_or_default()
    } else {
        ai::load_config(lib)?.model
    };
    // JSON escaping keeps the quoted data from closing the assistant's material delimiter.
    let material = serde_json::to_string(&json!({
        "writing_prompt": submission.prompt,
        "student_answer": submission.answer,
        "word_count": answer_word_count(submission.answer),
        "minimum_words": submission.minimum_words,
    }))?
    .replace('<', "\\u003c")
    .replace('>', "\\u003e");
    let target = crate::language::TargetLang::from_library(lib);
    let mut instruction = match (submission.subject, submission.mode) {
        (ReviewSubject::Writing, ReviewMode::Overview) => {
            target.writing_overview_prompt().to_string()
        }
        (ReviewSubject::Speaking, ReviewMode::Overview) => {
            target.speaking_overview_prompt().to_string()
        }
        (_, ReviewMode::LineEdits) => target.writing_edit_format().to_string(),
    };
    if submission.minimum_words.is_some() {
        let guidance = if target == crate::language::TargetLang::Es {
            if matches!(submission.mode, ReviewMode::LineEdits) {
                "Si minimum_words no es null y word_count es menor, indica en summary cuántas palabras faltan y qué ampliar, pero devuelve solo el JSON indicado."
            } else if matches!(submission.subject, ReviewSubject::Speaking) {
                "Si minimum_words no es null y word_count es menor, di cuántas palabras faltan y enseña a ampliar con naturalidad: razones, ejemplos concretos, experiencia personal, comparaciones o resultados; no repitas ni rellenes."
            } else {
                "Si minimum_words no es null y word_count es menor, indica cuántas palabras faltan y explica qué párrafos ampliar con razones, ejemplos, detalles, comparaciones o resultados, con un ejemplo; no sugieras relleno."
            }
        } else if matches!(submission.mode, ReviewMode::LineEdits) {
            "若 minimum_words 不为 null 且 word_count 低于它，请在 summary 中写明还差多少词，并指出可扩充的内容，但仍只返回规定的 JSON。"
        } else if matches!(submission.subject, ReviewSubject::Speaking) {
            "若 minimum_words 不为 null 且 word_count 低于它，请明确说明还差多少词，并教学生如何自然扩充：补充原因、具体例子、个人经历、对比或结果，给出可直接借鉴的说法，不要为凑字数重复或空泛展开。"
        } else {
            "若 minimum_words 不为 null 且 word_count 低于它，请先说明还差多少词，再具体教学生如何扩充：指出可在哪些段落补充原因、例子、细节、对比或结果，并提供一两句示范，不要建议重复内容或空泛凑字数。"
        };
        instruction.push_str(guidance);
    }
    let speaking_edits;
    let instruction = if matches!(
        (submission.subject, submission.mode),
        (ReviewSubject::Speaking, ReviewMode::LineEdits)
    ) {
        speaking_edits = if target == crate::language::TargetLang::Es {
            format!(
                "Es un borrador de respuesta oral: evalúa solo el texto y propón sugerencias naturales para hablar. {instruction}"
            )
        } else {
            format!("这是口语作答草稿，只评价文本，建议应自然且适合口头表达。{instruction}")
        };
        speaking_edits.as_str()
    } else {
        instruction.as_str()
    };
    let reply = ai::chat_stream(lib, instruction, &material, &[], cancel, progress)?;
    check_cancel(cancel)?;
    ensure!(!reply.answer.trim().is_empty(), "模型未返回批改意见");
    let (feedback, edits) = match submission.mode {
        ReviewMode::Overview => (reply.answer, None),
        ReviewMode::LineEdits => {
            let content = reply.answer.trim();
            let json = content
                .strip_prefix("```json")
                .or_else(|| content.strip_prefix("```"))
                .and_then(|body| body.strip_suffix("```"))
                .unwrap_or(content);
            let parsed: RevisionReply =
                serde_json::from_str(json).context("模型未返回可读取的逐处修改，请重新批改")?;
            revision_preview(submission.answer, &parsed.edits)?;
            (parsed.summary, Some(parsed.edits))
        }
    };
    Ok(Review {
        id: id(),
        prompt: submission.prompt.to_owned(),
        prompt_markdown: submission.prompt_markdown,
        answer: submission.answer.to_owned(),
        feedback,
        minimum_words: submission.minimum_words,
        edits,
        model,
        created_at: timestamp(),
    })
}
