use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::ops::Range;
use std::path::Path;

use anyhow::{Context, Result, bail};
use icu_normalizer::DecomposingNormalizer;
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

/// Markdown file stored at the root of each library.
pub const FILE_NAME: &str = "learning-skills.md";
pub const MAX_ANTI_EXAMPLES: usize = 10;

const PROVISIONAL_NAMESPACE: Uuid = Uuid::from_u128(0x7c1e_5a42_9b8d_4f3a_a6e2_1d94_8c57_3f60);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchMode {
    #[default]
    Lexical,
    Grammar,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GrammarPrefilter {
    #[default]
    #[serde(rename = "any")]
    Any,
    #[serde(rename = "en_v_ing")]
    EnPresentParticiple,
    #[serde(rename = "en_v_ed")]
    EnPastParticiple,
    #[serde(rename = "en_clause")]
    EnClause,
}

impl MatchMode {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Lexical => "lexical",
            Self::Grammar => "grammar",
        }
    }
}

impl GrammarPrefilter {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::EnPresentParticiple => "en_v_ing",
            Self::EnPastParticiple => "en_v_ed",
            Self::EnClause => "en_clause",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeuristicStatus {
    #[default]
    None,
    Ready,
    LlmFallback,
    Disabled,
}

impl HeuristicStatus {
    pub fn tag(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Ready => "ready",
            Self::LlmFallback => "llm_fallback",
            Self::Disabled => "disabled",
        }
    }

    pub fn from_tag(tag: &str) -> Option<Self> {
        match tag.trim() {
            "none" => Some(Self::None),
            "ready" => Some(Self::Ready),
            "llm_fallback" => Some(Self::LlmFallback),
            "disabled" => Some(Self::Disabled),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HeuristicMatcher {
    pub status: HeuristicStatus,
    pub compiler_version: u16,
    pub source_hash: String,
    pub eval_summary: String,
    pub script: String,
}

/// A single learning skill with lexical or grammar matching.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Skill {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub examples: Vec<String>,
    pub patterns: Vec<String>,
    pub sources: Vec<String>,
    pub enabled: bool,
    pub match_mode: MatchMode,
    pub prefilter: GrammarPrefilter,
    pub anti_examples: Vec<String>,
    pub heuristic: HeuristicMatcher,
}

impl Skill {
    pub fn grammar_revision(&self) -> String {
        use sha2::{Digest, Sha256};
        // Older scans could cache malformed model replies as negative results.
        let data = serde_json::to_vec(&(
            2_u8,
            self.match_mode,
            self.prefilter,
            &self.title,
            &self.summary,
            &self.examples,
            &self.anti_examples,
        ))
        .expect("serializable skill");
        hex::encode(Sha256::digest(data))
    }

    pub fn heuristic_revision(&self) -> String {
        use sha2::{Digest, Sha256};
        let data = serde_json::to_vec(&(
            self.heuristic.compiler_version,
            self.heuristic.status,
            &self.heuristic.script,
        ))
        .expect("serializable heuristic");
        hex::encode(Sha256::digest(data))
    }

    pub fn heuristic_source_hash(&self) -> String {
        use sha2::{Digest, Sha256};
        let data = serde_json::to_vec(&(
            self.match_mode,
            self.prefilter,
            &self.title,
            &self.summary,
            &self.examples,
            &self.anti_examples,
            &self.patterns,
        ))
        .expect("serializable skill source");
        hex::encode(Sha256::digest(data))
    }

    pub fn heuristic_is_stale(&self) -> bool {
        self.heuristic.status != HeuristicStatus::None
            && self.heuristic.source_hash != self.heuristic_source_hash()
    }
}

/// A phrase occurrence in the supplied text, using UTF-8 byte offsets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillMatch {
    pub id: String,
    pub range: Range<usize>,
}

const MAX_GAP_WORDS: usize = 3;
const MAX_GAPPED_SEGMENTS: usize = 4;

#[derive(Clone, Debug)]
struct IndexEntry {
    pattern: String,
    id: String,
    needs_start_boundary: bool,
    needs_end_boundary: bool,
}

#[derive(Clone, Debug)]
struct WordPattern {
    id: String,
    words: Vec<Vec<String>>,
}

#[derive(Clone, Debug)]
struct GappedPattern {
    id: String,
    segments: Vec<Vec<Vec<String>>>,
}

struct TextToken {
    range: Range<usize>,
    lemmas: Vec<String>,
}

/// Shared phrase matcher used by both material highlights and read-only
/// occurrence previews. Folding, Unicode normalization, Latin word-boundary
/// rules, lightweight English lemmatization, and explicit `...` bounded-gap
/// matching all live here so every surface stays consistent.
#[derive(Clone, Debug, Default)]
pub struct PatternMatcher {
    index: HashMap<char, Vec<IndexEntry>>,
    word_patterns: Vec<WordPattern>,
    word_index: HashMap<String, Vec<usize>>,
    gapped_patterns: Vec<GappedPattern>,
    gapped_index: HashMap<String, Vec<usize>>,
}

impl PatternMatcher {
    pub fn from_patterns(patterns: &[String]) -> Self {
        let mut matcher = Self::default();
        for pattern in patterns {
            matcher.add_pattern(pattern, String::new());
        }
        matcher
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty() && self.word_patterns.is_empty() && self.gapped_patterns.is_empty()
    }

    fn add_pattern(&mut self, pattern: &str, id: String) {
        let trimmed = pattern.trim();
        if trimmed.is_empty() {
            return;
        }
        if trimmed.contains("...") || trimmed.contains('…') {
            let normalized = trimmed.replace('…', "...");
            let raw_parts: Vec<&str> = normalized.split("...").collect();
            if raw_parts.iter().all(|part| part.trim().is_empty()) {
                return;
            }
            if raw_parts.len() >= 2 && raw_parts.len() <= MAX_GAPPED_SEGMENTS {
                let mut segments = Vec::with_capacity(raw_parts.len());
                let mut all_ascii = true;
                for part in raw_parts {
                    let Some(words) = parse_ascii_words(part.trim()) else {
                        all_ascii = false;
                        break;
                    };
                    segments.push(words_to_lemma_sets(&words));
                }
                if all_ascii {
                    let pat_idx = self.gapped_patterns.len();
                    for lemma in &segments[0][0] {
                        self.gapped_index
                            .entry(lemma.clone())
                            .or_default()
                            .push(pat_idx);
                    }
                    self.gapped_patterns.push(GappedPattern { id, segments });
                    return;
                }
            }
            add_literal_pattern(&mut self.index, trimmed, id);
            return;
        }
        if let Some(words) = parse_ascii_words(trimmed) {
            let lemma_sets = words_to_lemma_sets(&words);
            let pat_idx = self.word_patterns.len();
            for lemma in &lemma_sets[0] {
                self.word_index
                    .entry(lemma.clone())
                    .or_default()
                    .push(pat_idx);
            }
            self.word_patterns.push(WordPattern {
                id,
                words: lemma_sets,
            });
            return;
        }
        add_literal_pattern(&mut self.index, trimmed, id);
    }

    pub fn find_ranges(&self, text: &str) -> Vec<Range<usize>> {
        let mut ranges = self
            .find_all(text)
            .into_iter()
            .map(|hit| hit.range)
            .filter(|range| range.start < range.end)
            .collect::<Vec<_>>();
        ranges.sort_by(|a, b| a.start.cmp(&b.start).then(a.end.cmp(&b.end)));
        let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
        for range in ranges {
            if let Some(last) = merged.last_mut()
                && range.start <= last.end
            {
                last.end = last.end.max(range.end);
                continue;
            }
            merged.push(range);
        }
        merged
    }

    fn find_all(&self, text: &str) -> Vec<SkillMatch> {
        if self.is_empty() || text.is_empty() {
            return Vec::new();
        }
        let mut matches = Vec::new();
        if !self.index.is_empty() {
            self.find_literal_matches(text, &mut matches);
        }
        if !self.word_patterns.is_empty() || !self.gapped_patterns.is_empty() {
            self.find_word_and_gapped_matches(text, &mut matches, false);
        }
        matches.sort_by(|a, b| {
            a.range
                .start
                .cmp(&b.range.start)
                .then(a.range.end.cmp(&b.range.end))
                .then(a.id.cmp(&b.id))
        });
        matches.dedup_by(|a, b| a.id == b.id && a.range == b.range);
        matches
    }

    fn find_literal_matches(&self, text: &str, matches: &mut Vec<SkillMatch>) {
        let folded = fold_with_offsets(text);
        for (byte_idx, ch) in folded.text.char_indices() {
            if !folded.unit_starts[byte_idx] {
                continue;
            }
            let Some(entries) = self.index.get(&ch) else {
                continue;
            };
            for entry in entries {
                if !folded.text[byte_idx..].starts_with(&entry.pattern) {
                    continue;
                }
                let folded_end = byte_idx + entry.pattern.len();
                if !folded.unit_ends[folded_end] {
                    continue;
                }
                if folded.text[folded_end..]
                    .chars()
                    .next()
                    .is_some_and(is_combining_mark)
                {
                    continue;
                }
                let start = folded.offsets[byte_idx];
                let end = folded.offsets[folded_end];
                if text[start..].chars().next().is_some_and(is_combining_mark) {
                    continue;
                }
                if entry.needs_start_boundary
                    && text[..start]
                        .chars()
                        .next_back()
                        .is_some_and(is_latin_word_char)
                {
                    continue;
                }
                if entry.needs_end_boundary
                    && text[end..].chars().next().is_some_and(is_latin_word_char)
                {
                    continue;
                }
                matches.push(SkillMatch {
                    id: entry.id.clone(),
                    range: start..end,
                });
            }
        }
    }

    pub(crate) fn has_exact_gapped_match(&self, text: &str) -> bool {
        if self.gapped_patterns.is_empty() {
            return !self.find_ranges(text).is_empty();
        }
        let mut matches = Vec::new();
        self.find_word_and_gapped_matches(text, &mut matches, true);
        !matches.is_empty()
    }

    fn find_word_and_gapped_matches(&self, text: &str, matches: &mut Vec<SkillMatch>, exact: bool) {
        let tokens = tokenize_words(text);
        if tokens.is_empty() {
            return;
        }
        let mut candidate_ids = Vec::new();
        for start_idx in 0..tokens.len() {
            if tokens[start_idx].lemmas.is_empty() {
                continue;
            }
            if !self.word_patterns.is_empty() {
                candidate_ids.clear();
                for lemma in &tokens[start_idx].lemmas {
                    if let Some(indices) = self.word_index.get(lemma) {
                        candidate_ids.extend_from_slice(indices);
                    }
                }
                candidate_ids.sort_unstable();
                candidate_ids.dedup();
                for &pat_idx in &candidate_ids {
                    let pat = &self.word_patterns[pat_idx];
                    if let Some(end_idx) =
                        match_word_segment(text, &tokens, start_idx, &pat.words, exact)
                    {
                        matches.push(SkillMatch {
                            id: pat.id.clone(),
                            range: tokens[start_idx].range.start..tokens[end_idx].range.end,
                        });
                    }
                }
            }
            if !self.gapped_patterns.is_empty() {
                candidate_ids.clear();
                for lemma in &tokens[start_idx].lemmas {
                    if let Some(indices) = self.gapped_index.get(lemma) {
                        candidate_ids.extend_from_slice(indices);
                    }
                }
                candidate_ids.sort_unstable();
                candidate_ids.dedup();
                for &pat_idx in &candidate_ids {
                    let pat = &self.gapped_patterns[pat_idx];
                    if let Some(segment_ranges) =
                        match_gapped_pattern(text, &tokens, start_idx, &pat.segments, exact)
                    {
                        for range in segment_ranges {
                            matches.push(SkillMatch {
                                id: pat.id.clone(),
                                range,
                            });
                        }
                    }
                }
            }
        }
    }
}

fn parse_ascii_words(text: &str) -> Option<Vec<&str>> {
    let words: Vec<&str> = text.split_ascii_whitespace().collect();
    if words.is_empty() {
        return None;
    }
    if words
        .iter()
        .all(|word| !word.is_empty() && word.bytes().all(|b| b.is_ascii_alphabetic()))
    {
        Some(words)
    } else {
        None
    }
}

fn words_to_lemma_sets(words: &[&str]) -> Vec<Vec<String>> {
    words
        .iter()
        .map(|word| crate::english_lemmas::lemma_candidates(&word.to_ascii_lowercase()))
        .collect()
}

fn lemmas_intersect(pattern_lemmas: &[String], token_lemmas: &[String]) -> bool {
    pattern_lemmas
        .iter()
        .any(|p| token_lemmas.iter().any(|t| p == t))
}

fn match_word_segment(
    text: &str,
    tokens: &[TextToken],
    start_idx: usize,
    words: &[Vec<String>],
    exact: bool,
) -> Option<usize> {
    if start_idx + words.len() > tokens.len() {
        return None;
    }
    for (offset, pat_lemmas) in words.iter().enumerate() {
        let tok_idx = start_idx + offset;
        if offset > 0 {
            let between = &text[tokens[tok_idx - 1].range.end..tokens[tok_idx].range.start];
            if between.is_empty() || !between.chars().all(char::is_whitespace) {
                return None;
            }
        }
        let token = &tokens[tok_idx].lemmas;
        let matches = if exact {
            !token.is_empty() && pat_lemmas.first() == token.first()
        } else {
            lemmas_intersect(pat_lemmas, token)
        };
        if !matches {
            return None;
        }
    }
    Some(start_idx + words.len() - 1)
}

fn match_gapped_pattern(
    text: &str,
    tokens: &[TextToken],
    start_idx: usize,
    segments: &[Vec<Vec<String>>],
    exact: bool,
) -> Option<Vec<Range<usize>>> {
    let first_end = match_word_segment(text, tokens, start_idx, &segments[0], exact)?;
    let mut ranges = Vec::with_capacity(segments.len());
    ranges.push(tokens[start_idx].range.start..tokens[first_end].range.end);
    let mut prev_end = first_end;
    for segment in &segments[1..] {
        let mut matched_next = None;
        for gap in 0..=MAX_GAP_WORDS {
            let next_start = prev_end + 1 + gap;
            if next_start >= tokens.len() {
                break;
            }
            let between = &text[tokens[prev_end].range.end..tokens[next_start].range.start];
            if between.chars().any(is_clause_boundary) {
                break;
            }
            if let Some(next_end) = match_word_segment(text, tokens, next_start, segment, exact) {
                matched_next = Some((next_start, next_end));
                break;
            }
        }
        let (next_start, next_end) = matched_next?;
        ranges.push(tokens[next_start].range.start..tokens[next_end].range.end);
        prev_end = next_end;
    }
    Some(ranges)
}

fn tokenize_words(text: &str) -> Vec<TextToken> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let (start_byte, ch) = chars[i];
        if !(is_latin_word_char(ch) || is_combining_mark(ch)) {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < chars.len() {
            let c = chars[j].1;
            let internal_apostrophe = matches!(c, '\'' | '’')
                && j + 1 < chars.len()
                && is_latin_word_char(chars[j + 1].1);
            if is_latin_word_char(c) || is_combining_mark(c) || internal_apostrophe {
                j += 1;
            } else {
                break;
            }
        }
        let end_byte = if j < chars.len() {
            chars[j].0
        } else {
            text.len()
        };
        let slice = &text[start_byte..end_byte];
        let lemmas = if !slice.is_empty() && slice.bytes().all(|b| b.is_ascii_alphabetic()) {
            crate::english_lemmas::lemma_candidates(&slice.to_ascii_lowercase())
        } else {
            Vec::new()
        };
        tokens.push(TextToken {
            range: start_byte..end_byte,
            lemmas,
        });
        i = j;
    }
    tokens
}

fn is_clause_boundary(ch: char) -> bool {
    matches!(
        ch,
        ',' | '.'
            | ';'
            | ':'
            | '?'
            | '!'
            | '('
            | ')'
            | '['
            | ']'
            | '{'
            | '}'
            | '"'
            | '“'
            | '”'
            | '—'
            | '–'
            | '\n'
            | '\r'
            | '，'
            | '。'
            | '；'
            | '：'
            | '？'
            | '！'
            | '（'
            | '）'
            | '【'
            | '】'
    )
}

fn add_literal_pattern(index: &mut HashMap<char, Vec<IndexEntry>>, pattern: &str, id: String) {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return;
    }
    let folded_pattern = fold_pattern(trimmed);
    let Some(first) = folded_pattern.chars().next() else {
        return;
    };
    let first_base = folded_pattern.chars().find(|ch| !is_combining_mark(*ch));
    let last_base = folded_pattern
        .chars()
        .rev()
        .find(|ch| !is_combining_mark(*ch));
    index.entry(first).or_default().push(IndexEntry {
        pattern: folded_pattern,
        id,
        needs_start_boundary: first_base.is_some_and(is_latin_word_char),
        needs_end_boundary: last_base.is_some_and(is_latin_word_char),
    });
}

/// Parsed snapshot of `learning-skills.md` with a local phrase index.
#[derive(Clone, Debug, Default)]
pub struct SkillBook {
    skills: Vec<Skill>,
    entry_ids: Vec<String>,
    raw: String,
    existed: bool,
    matcher: PatternMatcher,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SectionKind {
    Examples,
    AntiExamples,
    Patterns,
    Sources,
    Heuristic,
    Other,
}

#[derive(Debug)]
struct Section {
    kind: SectionKind,
    heading_start: usize,
    content_start: usize,
    content_end: usize,
}

#[derive(Debug)]
struct ParsedDocumentEntry {
    start: usize,
    raw: String,
    skill: Skill,
    file_id: Option<String>,
}

#[derive(Debug)]
struct EntryLayout {
    heading_end: usize,
    heading_next: usize,
    preamble_end: usize,
    sections: Vec<Section>,
    file_id: Option<String>,
    enabled_comment: Option<(usize, usize, bool)>,
}

impl SkillBook {
    /// Load and parse a library's Markdown skills file. A missing file is empty.
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join(FILE_NAME);
        match fs::read_to_string(&path) {
            Ok(raw) => Self::from_raw(raw, true),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(err).with_context(|| format!("failed to read {}", path.display())),
        }
    }

    /// Parsed skills in document order.
    pub fn skills(&self) -> &[Skill] {
        &self.skills
    }

    /// Merge `incoming_raw` into `local_raw` by Skill ID (case-insensitive).
    /// Existing local Skills and surrounding Markdown stay intact; incoming
    /// Skills whose IDs are not present locally are appended cleanly.
    pub fn merge_markdown(local_raw: &str, incoming_raw: &str) -> Result<String> {
        let local_book = Self::from_raw(local_raw.to_string(), true)?;
        let incoming_book = Self::from_raw(incoming_raw.to_string(), true)?;
        if local_book.skills.is_empty() && local_raw.trim().is_empty() {
            return Ok(incoming_raw.to_string());
        }
        let parsed_local = parse_document(local_raw)?;
        let mut result_raw = String::new();
        if let Some(first) = parsed_local.first() {
            result_raw.push_str(&local_raw[..first.start]);
        } else {
            result_raw.push_str(local_raw);
        }
        for (i, entry) in parsed_local.iter().enumerate() {
            let entry_id = &local_book.entry_ids[i];
            if entry.file_id.is_none() {
                result_raw.push_str(&backfill_entry_id(&entry.raw, entry_id));
            } else {
                result_raw.push_str(&entry.raw);
            }
        }
        let mut seen_ids: HashSet<String> = local_book
            .entry_ids
            .iter()
            .map(|id| id.to_ascii_lowercase())
            .collect();
        let nl = newline_for(local_raw);
        let mut added = 0usize;
        for skill in &incoming_book.skills {
            let key = skill.id.to_ascii_lowercase();
            if seen_ids.insert(key) {
                ensure_entry_separation(&mut result_raw, &nl);
                result_raw.push_str(&render_new_entry(skill, &nl));
                added += 1;
            }
        }
        let merged = Self::from_raw(result_raw.clone(), true)?;
        if merged.skills.len() != local_book.skills.len() + added {
            bail!("merged learning-skills.md did not round-trip safely");
        }
        Ok(result_raw)
    }

    /// Create or update one skill while preserving the rest of the Markdown file.
    pub fn upsert(&self, root: &Path, skill: &Skill) -> Result<Self> {
        self.check_disk_version(root)?;

        let parsed = parse_document(&self.raw)?;
        if parsed.len() != self.entry_ids.len() {
            bail!("learning-skills.md changed while applying update");
        }

        if skill.anti_examples.len() > MAX_ANTI_EXAMPLES
            || skill
                .anti_examples
                .iter()
                .any(|text| text.trim().chars().count() > 180)
        {
            bail!("反例最多 {MAX_ANTI_EXAMPLES} 条，每条最多 180 个字符");
        }
        let normalized = normalize_skill(skill);
        if normalized.title.is_empty() {
            bail!("skill title must not be empty");
        }
        validate_generated_summary(&normalized.summary)?;
        if normalized.heuristic.status != HeuristicStatus::None
            && normalized.heuristic.script.len() > MAX_HEURISTIC_SCRIPT_BYTES
        {
            bail!("本地匹配脚本超过 8 KiB 限制");
        }

        let mut effective_id = normalized.id.clone();
        let mut target_index = None;
        let existing_target = !effective_id.is_empty();

        if effective_id.is_empty() {
            effective_id = Uuid::new_v4().to_string();
        } else if let Some(pos) = self
            .entry_ids
            .iter()
            .position(|existing| existing == &effective_id)
        {
            target_index = Some(pos);
        } else {
            bail!("unknown skill ID `{effective_id}`");
        }

        let mut updated_skill = normalized;
        updated_skill.id = effective_id.clone();

        let mut result_raw = String::new();
        if let Some(first) = parsed.first() {
            result_raw.push_str(&self.raw[..first.start]);
        } else {
            result_raw.push_str(&self.raw);
        }

        for (i, entry) in parsed.iter().enumerate() {
            let entry_id = &self.entry_ids[i];
            let entry_raw = if Some(i) == target_index {
                update_entry_raw(
                    &entry.raw,
                    &self.skills[i],
                    &updated_skill,
                    entry_id,
                    entry.file_id.is_none(),
                )?
            } else if entry.file_id.is_none() {
                backfill_entry_id(&entry.raw, entry_id)
            } else {
                entry.raw.clone()
            };
            result_raw.push_str(&entry_raw);
        }

        if !existing_target {
            let nl = newline_for(&self.raw);
            ensure_entry_separation(&mut result_raw, &nl);
            result_raw.push_str(&render_new_entry(&updated_skill, &nl));
        }

        let candidate = Self::from_raw(result_raw.clone(), true)?;
        let mut expected_ids = self.entry_ids.clone();
        if let Some(index) = target_index {
            if candidate.skills.len() != self.skills.len()
                || candidate.entry_ids != expected_ids
                || candidate.skills[index] != updated_skill
                || candidate
                    .skills
                    .iter()
                    .enumerate()
                    .any(|(i, skill)| i != index && skill != &self.skills[i])
            {
                bail!("updated skill did not round-trip safely; refusing to write");
            }
        } else {
            expected_ids.push(effective_id.clone());
            if candidate.skills.len() != self.skills.len() + 1
                || candidate.entry_ids != expected_ids
                || candidate.skills.last() != Some(&updated_skill)
                || candidate.skills[..self.skills.len()] != self.skills[..]
            {
                bail!("new skill could not be appended safely; refusing to write");
            }
        }

        if result_raw != self.raw || !self.existed {
            let invalidate = target_index
                .filter(|&index| {
                    self.skills[index].grammar_revision() != updated_skill.grammar_revision()
                })
                .map(|_| effective_id.as_str());
            write_with_cache(root, &result_raw, invalidate, || {
                self.check_disk_version(root)
            })?;
        }
        Ok(candidate)
    }

    /// Delete a skill by ID, leaving all other Markdown untouched.
    pub fn delete(&self, root: &Path, id: &str) -> Result<Self> {
        if id.trim().is_empty() {
            bail!("skill ID must not be empty");
        }
        self.check_disk_version(root)?;
        let parsed = parse_document(&self.raw)?;
        if parsed.len() != self.entry_ids.len() {
            bail!("learning-skills.md changed while applying delete");
        }
        let target = self.entry_ids.iter().position(|existing| existing == id);
        let Some(target) = target else {
            bail!("unknown skill ID `{id}`");
        };

        let mut result_raw = String::new();
        if let Some(first) = parsed.first() {
            result_raw.push_str(&self.raw[..first.start]);
        } else {
            result_raw.push_str(&self.raw);
        }
        for (i, entry) in parsed.iter().enumerate() {
            if i == target {
                continue;
            }
            if entry.file_id.is_none() {
                result_raw.push_str(&backfill_entry_id(&entry.raw, &self.entry_ids[i]));
            } else {
                result_raw.push_str(&entry.raw);
            }
        }

        let candidate = Self::from_raw(result_raw.clone(), true)?;
        let mut expected_ids = self.entry_ids.clone();
        expected_ids.remove(target);
        let mut expected_skills = self.skills.clone();
        if target < expected_skills.len() {
            expected_skills.remove(target);
        }
        if candidate.skills.len() != self.skills.len().saturating_sub(1)
            || candidate.entry_ids != expected_ids
            || candidate.skills != expected_skills
        {
            bail!("deleted skill did not update safely; refusing to write");
        }

        if result_raw != self.raw {
            write_with_cache(root, &result_raw, Some(id), || {
                self.check_disk_version(root)
            })?;
        }
        Ok(candidate)
    }

    /// Find all enabled skill phrase occurrences in `text`.
    pub fn matches(&self, text: &str) -> Vec<SkillMatch> {
        self.matcher.find_all(text)
    }

    fn from_raw(raw: String, existed: bool) -> Result<Self> {
        let parsed = parse_document(&raw)?;
        let mut skills = Vec::with_capacity(parsed.len());
        let mut entry_ids = Vec::with_capacity(parsed.len());
        let mut seen = HashSet::new();

        for (position, mut entry) in parsed.into_iter().enumerate() {
            let effective_id = if let Some(id) = entry.file_id.clone() {
                let key = id.to_ascii_lowercase();
                if !seen.insert(key) {
                    bail!(
                        "learning-skills.md: duplicate skill ID `{id}` in section {}",
                        position + 1
                    );
                }
                id
            } else {
                let key = format!("{position}:{}", entry.raw);
                Uuid::new_v5(&PROVISIONAL_NAMESPACE, key.as_bytes()).to_string()
            };
            entry.skill.id = effective_id.clone();
            entry_ids.push(effective_id);
            skills.push(entry.skill);
        }

        let mut matcher = PatternMatcher::default();
        for skill in &skills {
            if !skill.enabled || skill.match_mode == MatchMode::Grammar {
                continue;
            }
            for pattern in &skill.patterns {
                matcher.add_pattern(pattern, skill.id.clone());
            }
        }

        Ok(Self {
            skills,
            entry_ids,
            raw,
            existed,
            matcher,
        })
    }

    fn check_disk_version(&self, root: &Path) -> Result<()> {
        let path = root.join(FILE_NAME);
        match fs::read_to_string(&path) {
            Ok(current) => {
                if !self.existed || current != self.raw {
                    bail!("learning-skills.md was changed externally; reload before saving");
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if self.existed || !self.raw.is_empty() {
                    bail!("learning-skills.md was removed externally; reload before saving");
                }
            }
            Err(err) => {
                return Err(err).with_context(|| format!("failed to check {}", path.display()));
            }
        }
        Ok(())
    }
}

fn normalize_skill(skill: &Skill) -> Skill {
    let mut normalized = Skill {
        id: skill.id.trim().to_string(),
        title: clean_inline(&skill.title),
        summary: skill
            .summary
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .trim()
            .to_string(),
        examples: normalize_items(&skill.examples),
        patterns: normalize_items(&skill.patterns),
        sources: normalize_items(&skill.sources),
        enabled: skill.enabled,
        match_mode: skill.match_mode,
        prefilter: if skill.match_mode == MatchMode::Lexical && skill.anti_examples.is_empty() {
            GrammarPrefilter::Any
        } else {
            skill.prefilter
        },
        anti_examples: normalize_items(&skill.anti_examples),
        heuristic: skill.heuristic.clone(),
    };
    if normalized.heuristic.status == HeuristicStatus::None {
        normalized.heuristic = HeuristicMatcher::default();
    } else {
        normalized.heuristic.script = normalized
            .heuristic
            .script
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        normalized.heuristic.eval_summary = clean_inline(&normalized.heuristic.eval_summary);
        normalized.heuristic.source_hash = normalized.heuristic.source_hash.trim().to_string();
        if normalized.heuristic.compiler_version == 0 {
            normalized.heuristic.compiler_version = 1;
        }
        if normalized.heuristic.source_hash.is_empty() {
            normalized.heuristic.source_hash = normalized.heuristic_source_hash();
        }
    }
    normalized
}

fn validate_generated_summary(summary: &str) -> Result<()> {
    let mut fence = None;
    for &(start, end, _) in &line_spans(summary) {
        let line = &summary[start..end];
        if update_fence(line, &mut fence) {
            continue;
        }
        if parse_heading_level(line, 2).is_some() || parse_heading_level(line, 3).is_some() {
            bail!("skill summary contains a reserved Markdown heading");
        }
        if is_machine_metadata_prefix(line) {
            bail!("skill summary contains a reserved skill metadata comment");
        }
    }
    if fence.is_some() {
        bail!("skill summary contains an unclosed code fence");
    }
    Ok(())
}

fn normalize_items(items: &[String]) -> Vec<String> {
    items
        .iter()
        .map(|item| clean_inline(item))
        .filter(|item| !item.is_empty())
        .collect()
}

fn clean_inline(value: &str) -> String {
    value
        .replace("\r\n", " ")
        .replace(['\r', '\n'], " ")
        .trim()
        .to_string()
}

fn parse_document(raw: &str) -> Result<Vec<ParsedDocumentEntry>> {
    let spans = line_spans(raw);
    let mut headings = Vec::new();
    let mut fence: Option<(char, usize)> = None;

    for &(start, end, _) in &spans {
        let line = &raw[start..end];
        if update_fence(line, &mut fence) {
            continue;
        }
        if let Some(title) = parse_heading_level(line, 2) {
            headings.push((start, title.trim().to_string()));
        }
    }

    let mut entries = Vec::with_capacity(headings.len());
    for (i, (start, _)) in headings.iter().enumerate() {
        let end = headings.get(i + 1).map(|(s, _)| *s).unwrap_or(raw.len());
        let entry_raw = &raw[*start..end];
        let layout = analyze_entry(entry_raw)?;
        let skill = skill_from_layout(entry_raw, &layout)?;
        entries.push(ParsedDocumentEntry {
            start: *start,
            raw: entry_raw.to_string(),
            skill,
            file_id: layout.file_id,
        });
    }
    Ok(entries)
}

fn analyze_entry(raw: &str) -> Result<EntryLayout> {
    let spans = line_spans(raw);
    let Some(&(_, first_end, first_next)) = spans.first() else {
        return Ok(EntryLayout {
            heading_end: 0,
            heading_next: 0,
            preamble_end: 0,
            sections: Vec::new(),
            file_id: None,
            enabled_comment: None,
        });
    };

    let mut sections = Vec::new();
    let mut section_starts = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut file_id = None;
    let mut enabled_comment = None;
    let mut saw_id_comment = false;
    let mut saw_enabled_comment = false;

    for &(start, end, next) in spans.iter().skip(1) {
        let line = &raw[start..end];
        if update_fence(line, &mut fence) {
            continue;
        }
        if let Some(title) = parse_heading_level(line, 3) {
            section_starts.push((start, next, classify_section(title.trim())));
            continue;
        }
        if let Some(meta) = parse_metadata_line(line) {
            match meta {
                Meta::Mode(_) | Meta::Prefilter(_) => {}
                Meta::Id(value) => {
                    if saw_id_comment {
                        bail!("duplicate skill-id metadata comment in one section");
                    }
                    if value.is_empty() {
                        bail!("empty skill ID comment");
                    }
                    saw_id_comment = true;
                    file_id = Some(value);
                }
                Meta::Enabled(enabled) => {
                    if saw_enabled_comment {
                        bail!("duplicate skill-enabled metadata comment in one section");
                    }
                    saw_enabled_comment = true;
                    enabled_comment = Some((start, next, enabled));
                }
            }
        } else if is_machine_metadata_prefix(line) {
            bail!("malformed skill metadata comment");
        }
    }

    let preamble_end = section_starts
        .first()
        .map(|(start, _, _)| *start)
        .unwrap_or(raw.len());

    for i in 0..section_starts.len() {
        let (heading_start, content_start, kind) = section_starts[i];
        let content_end = section_starts
            .get(i + 1)
            .map(|(start, _, _)| *start)
            .unwrap_or(raw.len());
        sections.push(Section {
            kind,
            heading_start,
            content_start,
            content_end,
        });
    }

    Ok(EntryLayout {
        heading_end: first_end,
        heading_next: first_next,
        preamble_end,
        sections,
        file_id,
        enabled_comment,
    })
}

fn skill_from_layout(raw: &str, layout: &EntryLayout) -> Result<Skill> {
    let spans = line_spans(raw);
    let first_line = spans
        .first()
        .map(|&(start, end, _)| &raw[start..end])
        .unwrap_or("");
    let title = parse_heading_level(first_line, 2)
        .map(|value| value.trim().to_string())
        .unwrap_or_default();

    let preamble_body = &raw[layout.heading_next.min(raw.len())..layout.preamble_end];
    let mut match_mode = MatchMode::default();
    let mut prefilter = GrammarPrefilter::default();
    let mut summary_lines = Vec::new();
    let mut fence = None;
    for &(start, end, _) in &line_spans(preamble_body) {
        let line = &preamble_body[start..end];
        if update_fence(line, &mut fence) {
            summary_lines.push(line);
            continue;
        }
        if let Some(meta) = parse_metadata_line(line) {
            match meta {
                Meta::Mode(value) => match_mode = value,
                Meta::Prefilter(value) => prefilter = value,
                _ => {}
            }
            continue;
        }
        summary_lines.push(line);
    }
    let summary = summary_lines.join("\n").trim().to_string();

    let mut examples = Vec::new();
    let mut anti_examples = Vec::new();
    let mut patterns = Vec::new();
    let mut sources = Vec::new();
    let mut heuristic = HeuristicMatcher::default();
    for section in &layout.sections {
        let content = &raw[section.content_start..section.content_end];
        match section.kind {
            SectionKind::Examples => examples = parse_section_list(content),
            SectionKind::AntiExamples => anti_examples = parse_section_list(content),
            SectionKind::Patterns => patterns = parse_section_list(content),
            SectionKind::Sources => sources = parse_section_list(content),
            SectionKind::Heuristic => {
                if let Some(parsed) = parse_heuristic_section(content) {
                    heuristic = parsed;
                }
            }
            SectionKind::Other => {}
        }
    }

    let enabled = !matches!(layout.enabled_comment, Some((_, _, false)));
    let mut skill = Skill {
        id: String::new(),
        title,
        summary,
        examples,
        patterns,
        sources,
        enabled,
        match_mode,
        prefilter,
        anti_examples,
        heuristic,
    };
    if skill.heuristic.status != HeuristicStatus::None && skill.heuristic.source_hash.is_empty() {
        skill.heuristic.source_hash = skill.heuristic_source_hash();
    }
    Ok(skill)
}

fn classify_section(title: &str) -> SectionKind {
    match title {
        "反例" | "Anti-examples" => SectionKind::AntiExamples,
        "例句" => SectionKind::Examples,
        "匹配写法" => SectionKind::Patterns,
        "来源" => SectionKind::Sources,
        "匹配规则" => SectionKind::Heuristic,
        _ => SectionKind::Other,
    }
}

const MAX_HEURISTIC_SCRIPT_BYTES: usize = 8 * 1024;

fn longest_backtick_run(text: &str) -> usize {
    let mut longest = 0usize;
    let mut current = 0usize;
    for ch in text.chars() {
        if ch == '`' {
            current += 1;
            longest = longest.max(current);
        } else {
            current = 0;
        }
    }
    longest
}

fn render_heuristic_section(heuristic: &HeuristicMatcher, nl: &str) -> String {
    let fence = "`".repeat(longest_backtick_run(&heuristic.script).max(2) + 1);
    let mut out = String::new();
    out.push_str("### 匹配规则");
    out.push_str(nl);
    out.push_str(&format!("- 状态: {}", heuristic.status.tag()));
    out.push_str(nl);
    out.push_str(&format!("- 版本: {}", heuristic.compiler_version));
    out.push_str(nl);
    out.push_str(&format!("- 摘要: {}", heuristic.eval_summary));
    out.push_str(nl);
    out.push_str(&format!("- 哈希: {}", heuristic.source_hash));
    out.push_str(nl);
    out.push_str(&format!("{fence}js skill-matcher"));
    out.push_str(nl);
    out.push_str(&heuristic.script);
    out.push_str(nl);
    out.push_str(&fence);
    out.push_str(nl);
    out
}

fn parse_heuristic_section(content: &str) -> Option<HeuristicMatcher> {
    let mut status = None;
    let mut version = 1u16;
    let mut summary = String::new();
    let mut source_hash = String::new();
    let mut fence: Option<(char, usize, usize)> = None;
    for &(start, end, next) in &line_spans(content) {
        let line = &content[start..end];
        if let Some((ch, count, script_start)) = fence {
            let spaces = line.bytes().take_while(|b| *b == b' ').count();
            let rest = &line[spaces.min(line.len())..];
            let run = rest.chars().take_while(|c| *c == ch).count();
            if run >= count && rest[run..].trim().is_empty() {
                let raw_script = &content[script_start..start];
                let script = raw_script
                    .strip_suffix("\r\n")
                    .or_else(|| raw_script.strip_suffix('\n'))
                    .unwrap_or(raw_script)
                    .to_string();
                if script.len() > MAX_HEURISTIC_SCRIPT_BYTES {
                    return None;
                }
                let status = status?;
                return Some(HeuristicMatcher {
                    status,
                    compiler_version: version,
                    source_hash,
                    eval_summary: summary,
                    script,
                });
            }
            continue;
        }
        if let Some((ch, count)) = open_fence_info(line) {
            fence = Some((ch, count, next));
            continue;
        }
        if let Some(item) = parse_bullet(line)
            && let Some((key, value)) = item.split_once(':')
        {
            let value = value.trim();
            match key.trim() {
                "状态" => status = HeuristicStatus::from_tag(value),
                "版本" => version = value.parse().ok()?,
                "摘要" => summary = value.to_string(),
                "哈希" => source_hash = value.to_string(),
                _ => {}
            }
        }
    }
    None
}

fn open_fence_info(line: &str) -> Option<(char, usize)> {
    let spaces = line.bytes().take_while(|b| *b == b' ').count();
    if spaces > 3 {
        return None;
    }
    let rest = &line[spaces..];
    let first = rest.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let run = rest.chars().take_while(|c| *c == first).count();
    if run < 3 || !rest[run..].contains("skill-matcher") {
        return None;
    }
    Some((first, run))
}

fn parse_section_list(content: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for &(start, end, _) in &line_spans(content) {
        let line = &content[start..end];
        if update_fence(line, &mut fence) {
            continue;
        }
        if let Some(item) = parse_bullet(line)
            && !item.is_empty()
        {
            items.push(item);
        }
    }
    items
}

fn parse_bullet(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let rest = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))?;
    Some(rest.trim().to_string())
}

enum Meta {
    Id(String),
    Enabled(bool),
    Mode(MatchMode),
    Prefilter(GrammarPrefilter),
}

fn is_machine_metadata_prefix(line: &str) -> bool {
    let trimmed = line.trim_start();
    [
        "<!-- skill-id:",
        "<!-- skill-enabled:",
        "<!-- match_mode:",
        "<!-- prefilter:",
    ]
    .iter()
    .any(|prefix| trimmed.starts_with(prefix))
}

fn parse_metadata_line(line: &str) -> Option<Meta> {
    let trimmed = line.trim();
    if !is_machine_metadata_prefix(trimmed) {
        return None;
    }
    let inner = trimmed.strip_prefix("<!--")?.strip_suffix("-->")?.trim();
    let (key, value) = inner.split_once(':')?;
    match key.trim() {
        "match_mode" => serde_json::from_value(serde_json::json!(value.trim()))
            .ok()
            .map(Meta::Mode),
        "prefilter" => serde_json::from_value(serde_json::json!(value.trim()))
            .ok()
            .map(Meta::Prefilter),
        "skill-id" => Some(Meta::Id(value.trim().to_string())),
        "skill-enabled" => {
            let value = value.trim().to_ascii_lowercase();
            let enabled = match value.as_str() {
                "false" | "0" | "no" | "off" | "paused" => false,
                "true" | "1" | "yes" | "on" => true,
                _ => return None,
            };
            Some(Meta::Enabled(enabled))
        }
        _ => None,
    }
}

fn update_entry_raw(
    raw: &str,
    original: &Skill,
    updated: &Skill,
    effective_id: &str,
    needs_id_backfill: bool,
) -> Result<String> {
    let layout = analyze_entry(raw)?;
    let nl = newline_for(raw);
    let new_title = clean_inline(&updated.title);
    let title_changed = new_title != original.title;
    let new_summary = updated.summary.trim();
    let summary_changed = new_summary != original.summary.trim();
    let enabled_changed = updated.enabled != original.enabled;
    let new_examples = normalize_items(&updated.examples);
    let new_patterns = normalize_items(&updated.patterns);
    let new_sources = normalize_items(&updated.sources);
    let heuristic_changed = original.heuristic != updated.heuristic;
    let existing_heuristic = layout
        .sections
        .iter()
        .find(|section| section.kind == SectionKind::Heuristic);

    let mut replacements: Vec<(usize, usize, String)> = Vec::new();

    if summary_changed
        || original.match_mode != updated.match_mode
        || original.prefilter != updated.prefilter
        || original.anti_examples.is_empty() != updated.anti_examples.is_empty()
    {
        let heading = if title_changed {
            format!("## {new_title}")
        } else {
            raw[..layout.heading_end].to_string()
        };
        let mut lines = vec![heading, format!("<!-- skill-id: {effective_id} -->")];
        if !updated.enabled {
            lines.push("<!-- skill-enabled: false -->".to_string());
        }
        lines.extend(grammar_metadata(updated));
        if !new_summary.is_empty() {
            lines.push(String::new());
            lines.push(new_summary.to_string());
        }
        let mut preamble = lines.join(&nl);
        preamble.push_str(&nl);
        if layout.preamble_end < raw.len() && !preamble.ends_with(&format!("{nl}{nl}")) {
            preamble.push_str(&nl);
        }
        replacements.push((0, layout.preamble_end, preamble));
    } else {
        if title_changed {
            replacements.push((0, layout.heading_end, format!("## {new_title}")));
        }

        let mut insert_after_heading = String::new();
        if needs_id_backfill {
            insert_after_heading.push_str(&format!("<!-- skill-id: {effective_id} -->{nl}"));
        }

        if enabled_changed {
            if let Some((start, end, _)) = layout.enabled_comment {
                let line = if updated.enabled && layout.enabled_comment.is_some() {
                    // Preserve explicit enabled comments only when already true.
                    if let Some((_, _, true)) = layout.enabled_comment {
                        raw[start..end].to_string()
                    } else {
                        String::new()
                    }
                } else {
                    format!("<!-- skill-enabled: false -->{nl}")
                };
                replacements.push((start, end, line));
            } else if !updated.enabled {
                insert_after_heading.push_str(&format!("<!-- skill-enabled: false -->{nl}"));
            }
        }

        if !insert_after_heading.is_empty() {
            let insert_at = if layout.heading_next == 0 {
                0
            } else {
                layout.heading_next
            };
            let insertion = if !raw.ends_with('\n') && insert_at == raw.len() {
                format!("{nl}{insert_after_heading}")
            } else {
                insert_after_heading
            };
            replacements.push((insert_at, insert_at, insertion));
        }
    }

    apply_section_updates(
        raw,
        &layout,
        SectionKind::Examples,
        &original.examples,
        &new_examples,
        &nl,
        &mut replacements,
    );
    apply_section_updates(
        raw,
        &layout,
        SectionKind::Patterns,
        &original.patterns,
        &new_patterns,
        &nl,
        &mut replacements,
    );
    apply_section_updates(
        raw,
        &layout,
        SectionKind::Sources,
        &original.sources,
        &new_sources,
        &nl,
        &mut replacements,
    );

    apply_section_updates(
        raw,
        &layout,
        SectionKind::AntiExamples,
        &original.anti_examples,
        &updated.anti_examples,
        &nl,
        &mut replacements,
    );
    if heuristic_changed && let Some(section) = existing_heuristic {
        let replacement = if updated.heuristic.status == HeuristicStatus::None {
            String::new()
        } else {
            render_heuristic_section(&updated.heuristic, &nl)
        };
        replacements.push((section.heading_start, section.content_end, replacement));
    }
    let missing = [
        (SectionKind::AntiExamples, "反例", &updated.anti_examples),
        (SectionKind::Examples, "例句", &new_examples),
        (SectionKind::Patterns, "匹配写法", &new_patterns),
        (SectionKind::Sources, "来源", &new_sources),
    ];
    let mut appended_sections = String::new();
    for (kind, heading, items) in missing {
        if items.is_empty() || layout.sections.iter().any(|s| s.kind == kind) {
            continue;
        }
        if !appended_sections.is_empty() {
            appended_sections.push_str(&nl);
        }
        appended_sections.push_str(&render_section(heading, items, &nl));
    }
    if heuristic_changed
        && updated.heuristic.status != HeuristicStatus::None
        && existing_heuristic.is_none()
    {
        if !appended_sections.is_empty() {
            appended_sections.push_str(&nl);
        }
        appended_sections.push_str(&render_heuristic_section(&updated.heuristic, &nl));
    }
    if !appended_sections.is_empty() {
        let mut prefix = String::new();
        if !raw.ends_with('\n') {
            prefix.push_str(&nl);
        }
        if !raw.ends_with(&format!("{nl}{nl}")) && !raw.ends_with("\n\n") {
            prefix.push_str(&nl);
        }
        replacements.push((raw.len(), raw.len(), format!("{prefix}{appended_sections}")));
    }

    if replacements.is_empty() {
        return Ok(raw.to_string());
    }
    replacements.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    let mut out = raw.to_string();
    let mut last_start = usize::MAX;
    for (start, end, replacement) in replacements {
        if end > last_start {
            bail!("overlapping edits while updating learning skill");
        }
        if start <= end && end <= out.len() {
            out.replace_range(start..end, &replacement);
            last_start = start;
        }
    }
    Ok(out)
}

fn apply_section_updates(
    raw: &str,
    layout: &EntryLayout,
    kind: SectionKind,
    original: &[String],
    updated: &[String],
    nl: &str,
    replacements: &mut Vec<(usize, usize, String)>,
) {
    if original == updated {
        return;
    }
    let mut first_section = None;
    for section in &layout.sections {
        if section.kind == kind {
            first_section = Some(section);
        }
    }
    if let Some(section) = first_section {
        let content = &raw[section.content_start..section.content_end];
        let replacement = render_list_content(content, updated, nl);
        if kind == SectionKind::AntiExamples && updated.is_empty() && replacement.trim().is_empty()
        {
            replacements.push((section.heading_start, section.content_end, String::new()));
        } else {
            replacements.push((section.content_start, section.content_end, replacement));
        }
        // Any duplicate sections of the same kind also get the updated list.
        let mut skipped_first = false;
        for section in &layout.sections {
            if section.kind != kind {
                continue;
            }
            if !skipped_first && section.heading_start == first_section.unwrap().heading_start {
                skipped_first = true;
                continue;
            }
            let content = &raw[section.content_start..section.content_end];
            replacements.push((
                section.content_start,
                section.content_end,
                render_list_content(content, updated, nl),
            ));
        }
    }
}

fn render_list_content(content: &str, items: &[String], nl: &str) -> String {
    let spans = line_spans(content);
    let mut fence: Option<(char, usize)> = None;
    let mut item_lines = vec![false; spans.len()];
    let mut has_item = false;
    for (idx, &(start, end, _)) in spans.iter().enumerate() {
        let line = &content[start..end];
        if update_fence(line, &mut fence) {
            continue;
        }
        if parse_bullet(line).is_some() {
            item_lines[idx] = true;
            has_item = true;
        }
    }

    if !has_item {
        let mut out = content.to_string();
        if items.is_empty() {
            return out;
        }
        if !out.is_empty() {
            if !out.ends_with('\n') {
                out.push_str(nl);
            }
            if !out.ends_with("\n\n") && !out.ends_with(&format!("{nl}{nl}")) {
                out.push_str(nl);
            }
        }
        for item in items {
            out.push_str(&format!("- {item}{nl}"));
        }
        return out;
    }

    let mut out = String::new();
    let mut wrote_items = false;
    for (idx, &(start, end, next)) in spans.iter().enumerate() {
        if item_lines[idx] {
            if !wrote_items {
                for item in items {
                    out.push_str(&format!("- {item}{nl}"));
                }
                wrote_items = true;
            }
            continue;
        }
        // Preserve exact line endings for untouched lines.
        if next <= content.len() {
            out.push_str(&content[start..next]);
        } else {
            out.push_str(&content[start..end]);
        }
    }
    out
}

fn render_section(heading: &str, items: &[String], nl: &str) -> String {
    let mut out = format!("### {heading}{nl}{nl}");
    for item in items {
        out.push_str(&format!("- {item}{nl}"));
    }
    out
}

fn grammar_metadata(skill: &Skill) -> Vec<String> {
    if skill.match_mode == MatchMode::Lexical && skill.anti_examples.is_empty() {
        return Vec::new();
    }
    vec![
        format!("<!-- match_mode: {} -->", skill.match_mode.tag()),
        format!("<!-- prefilter: {} -->", skill.prefilter.tag()),
    ]
}

fn render_new_entry(skill: &Skill, nl: &str) -> String {
    let mut lines = vec![
        format!("## {}", clean_inline(&skill.title)),
        format!("<!-- skill-id: {} -->", skill.id),
    ];
    if !skill.enabled {
        lines.push("<!-- skill-enabled: false -->".to_string());
    }
    lines.extend(grammar_metadata(skill));
    let summary = skill.summary.trim();
    if !summary.is_empty() {
        lines.push(String::new());
        lines.push(summary.to_string());
    }
    for (heading, items) in [
        ("例句", &skill.examples),
        ("反例", &skill.anti_examples),
        ("匹配写法", &skill.patterns),
        ("来源", &skill.sources),
    ] {
        if items.is_empty() {
            continue;
        }
        lines.push(String::new());
        lines.push(format!("### {heading}"));
        lines.push(String::new());
        for item in items {
            lines.push(format!("- {item}"));
        }
    }
    let mut out = lines.join(nl);
    out.push_str(nl);
    if skill.heuristic.status != HeuristicStatus::None {
        if !out.ends_with(&format!("{nl}{nl}")) && !out.ends_with("\n\n") {
            out.push_str(nl);
        }
        out.push_str(&render_heuristic_section(&skill.heuristic, nl));
    }
    out
}

fn backfill_entry_id(raw: &str, id: &str) -> String {
    let spans = line_spans(raw);
    let Some(&(_, _, next)) = spans.first() else {
        return format!("<!-- skill-id: {id} -->");
    };
    let nl = newline_for(raw);
    let mut out = String::with_capacity(raw.len() + id.len() + 32);
    if next <= raw.len() {
        out.push_str(&raw[..next]);
        if next == raw.len() && !raw.ends_with('\n') {
            out.push_str(&nl);
        }
        out.push_str(&format!("<!-- skill-id: {id} -->{nl}"));
        if next < raw.len() {
            out.push_str(&raw[next..]);
        }
    } else {
        out.push_str(raw);
        out.push_str(&format!("{nl}<!-- skill-id: {id} -->{nl}"));
    }
    out
}

fn ensure_entry_separation(raw: &mut String, nl: &str) {
    if raw.is_empty() {
        return;
    }
    if !raw.ends_with('\n') {
        raw.push_str(nl);
    }
    if !raw.ends_with("\n\n") && !raw.ends_with(&format!("{nl}{nl}")) {
        raw.push_str(nl);
    }
}

fn write_with_cache(
    root: &Path,
    contents: &str,
    invalidate: Option<&str>,
    verify_version: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let Some(id) = invalidate.filter(|_| root.join("clarora.db").is_file()) else {
        return write_atomic(root, contents, verify_version);
    };
    let mut db = crate::data::Library {
        root: root.to_path_buf(),
    }
    .db()?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute(
        "DELETE FROM skill_grammar_matches WHERE skill_id = ?1",
        [id],
    )?;
    tx.execute(
        "UPDATE skill_grammar_cache_state SET revision = revision + 1 WHERE id = 1",
        [],
    )?;
    write_atomic(root, contents, verify_version)?;
    tx.commit()?;
    Ok(())
}

fn write_atomic<F>(root: &Path, contents: &str, verify_version: F) -> Result<()>
where
    F: FnOnce() -> Result<()>,
{
    fs::create_dir_all(root)
        .with_context(|| format!("failed to create directory {}", root.display()))?;
    let target = root.join(FILE_NAME);
    let mut temp = tempfile::Builder::new()
        .prefix(".learning-skills-")
        .suffix(".tmp")
        .tempfile_in(root)
        .with_context(|| format!("failed to create temporary file in {}", root.display()))?;
    temp.write_all(contents.as_bytes())
        .with_context(|| format!("failed to write {}", target.display()))?;
    temp.as_file()
        .sync_all()
        .with_context(|| format!("failed to sync {}", target.display()))?;
    verify_version()?;
    temp.persist(&target)
        .map_err(|err| err.error)
        .with_context(|| format!("failed to replace {}", target.display()))?;
    Ok(())
}

fn line_spans(s: &str) -> Vec<(usize, usize, usize)> {
    let bytes = s.as_bytes();
    let mut result = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let mut j = i;
        while j < bytes.len() && bytes[j] != b'\n' {
            j += 1;
        }
        let mut end = j;
        if end > start && bytes[end - 1] == b'\r' {
            end -= 1;
        }
        let next = if j < bytes.len() { j + 1 } else { j };
        result.push((start, end, next));
        i = next;
    }
    result
}

fn newline_for(s: &str) -> String {
    if s.contains("\r\n") {
        "\r\n".to_string()
    } else {
        "\n".to_string()
    }
}

fn parse_heading_level(line: &str, level: usize) -> Option<&str> {
    let mut spaces = 0;
    for ch in line.chars() {
        if ch == ' ' && spaces < 4 {
            spaces += 1;
        } else {
            break;
        }
    }
    if spaces > 3 {
        return None;
    }
    let rest = &line[spaces..];
    let hashes = rest.bytes().take_while(|b| *b == b'#').count();
    if hashes != level {
        return None;
    }
    let after = &rest[hashes..];
    if after.is_empty() {
        return Some("");
    }
    let first = after.chars().next()?;
    if first != ' ' && first != '\t' {
        return None;
    }
    Some(after.trim_start_matches([' ', '\t']).trim())
}

fn update_fence(line: &str, fence: &mut Option<(char, usize)>) -> bool {
    let spaces = line.bytes().take_while(|b| *b == b' ').count();
    if spaces > 3 {
        return fence.is_some();
    }
    let rest = &line[spaces..];
    if let Some((ch, count)) = *fence {
        let run = rest.chars().take_while(|c| *c == ch).count();
        if run >= count && rest[run..].trim().is_empty() {
            *fence = None;
        }
        return true;
    }
    let Some(first) = rest.chars().next() else {
        return false;
    };
    if first != '`' && first != '~' {
        return false;
    }
    let run = rest.chars().take_while(|c| *c == first).count();
    if run < 3 {
        return false;
    }
    *fence = Some((first, run));
    true
}

struct FoldedText {
    text: String,
    offsets: Vec<usize>,
    unit_starts: Vec<bool>,
    unit_ends: Vec<bool>,
}

fn fold_with_offsets(text: &str) -> FoldedText {
    let units = normalized_units(text);
    let mut folded = String::new();
    let mut bounds = Vec::with_capacity(units.len());
    for (normalized, original_start, original_end) in units {
        let start_byte = folded.len();
        folded.push_str(&normalized);
        let end_byte = folded.len();
        bounds.push((start_byte, end_byte, original_start, original_end));
    }
    let mut offsets = vec![0usize; folded.len() + 1];
    let mut unit_starts = vec![false; folded.len() + 1];
    let mut unit_ends = vec![false; folded.len() + 1];
    for (start_byte, end_byte, original_start, original_end) in bounds {
        unit_starts[start_byte] = true;
        unit_ends[end_byte] = true;
        offsets[start_byte] = original_start;
        offsets[end_byte] = original_end;
        for slot in offsets.iter_mut().take(end_byte).skip(start_byte + 1) {
            *slot = original_start;
        }
    }
    FoldedText {
        text: folded,
        offsets,
        unit_starts,
        unit_ends,
    }
}

fn fold_pattern(pattern: &str) -> String {
    normalized_units(pattern)
        .into_iter()
        .map(|(normalized, _, _)| normalized)
        .collect()
}

fn normalized_units(text: &str) -> Vec<(String, usize, usize)> {
    let nfd = DecomposingNormalizer::new_nfd();
    let mut units = Vec::new();
    let mut whitespace_start: Option<usize> = None;
    let mut whitespace_end = 0usize;
    for (start, grapheme) in text.grapheme_indices(true) {
        let end = start + grapheme.len();
        if grapheme.chars().all(char::is_whitespace) {
            if whitespace_start.is_none() {
                whitespace_start = Some(start);
            }
            whitespace_end = end;
            continue;
        }
        if let Some(ws_start) = whitespace_start.take() {
            units.push((" ".to_string(), ws_start, whitespace_end));
        }
        let lowered = grapheme.to_lowercase();
        let normalized = nfd.normalize(&lowered);
        units.push((normalized.into_owned(), start, end));
    }
    if let Some(ws_start) = whitespace_start {
        units.push((" ".to_string(), ws_start, whitespace_end));
    }
    units
}

fn is_combining_mark(ch: char) -> bool {
    matches!(
        ch,
        '\u{0300}'..='\u{036F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{FE20}'..='\u{FE2F}'
    )
}

fn is_latin_word_char(ch: char) -> bool {
    if ch == '_' || ch.is_ascii_alphanumeric() {
        return true;
    }
    ch.is_alphanumeric() && !is_cjk(ch)
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch,
        '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{20000}'..='\u{2A6DF}'
            | '\u{2A700}'..='\u{2EBEF}'
            | '\u{30000}'..='\u{3134F}'
    )
}

#[cfg(test)]
mod grammar_tests {
    use super::*;

    #[test]
    fn grammar_markdown_round_trip_and_edit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let grammar = Skill {
            title: "noun + present participle".into(),
            summary: "A participial phrase modifying a noun.".into(),
            examples: vec!["The man standing there.".into()],
            anti_examples: vec!["He is standing there.".into()],
            match_mode: MatchMode::Grammar,
            prefilter: GrammarPrefilter::EnPresentParticiple,
            enabled: true,
            ..Default::default()
        };
        let book = SkillBook::load(dir.path())?.upsert(dir.path(), &grammar)?;
        let mut saved = book.skills()[0].clone();
        assert_eq!(saved.match_mode, MatchMode::Grammar);
        assert_eq!(saved.prefilter, grammar.prefilter);
        assert_eq!(saved.anti_examples, grammar.anti_examples);
        assert!(saved.patterns.is_empty());
        for invalid in [
            vec!["x".repeat(181)],
            vec!["example".to_string(); MAX_ANTI_EXAMPLES + 1],
        ] {
            let mut edited = saved.clone();
            edited.anti_examples = invalid;
            assert!(book.upsert(dir.path(), &edited).is_err());
            assert_eq!(SkillBook::load(dir.path())?.skills()[0], saved);
        }
        let original_revision = saved.grammar_revision();
        let raw = fs::read_to_string(dir.path().join(FILE_NAME))?;
        assert!(raw.contains("<!-- match_mode: grammar -->"));
        assert!(raw.contains("<!-- prefilter: en_v_ing -->"));
        assert!(raw.contains("### 反例"));
        saved.prefilter = GrammarPrefilter::Any;
        saved.anti_examples.push("I enjoy swimming.".into());
        let book = book.upsert(dir.path(), &saved)?;
        assert_eq!(book.skills()[0], saved);
        assert_ne!(saved.grammar_revision(), original_revision);
        saved.match_mode = MatchMode::Lexical;
        saved.anti_examples.clear();
        let book = book.upsert(dir.path(), &saved)?;
        assert_eq!(book.skills()[0], saved);
        let raw = fs::read_to_string(dir.path().join(FILE_NAME))?;
        assert!(!raw.contains("match_mode"));
        assert!(!raw.contains("prefilter"));
        assert!(!raw.contains("### 反例"));
        Ok(())
    }

    #[test]
    fn heuristic_markdown_round_trip_and_legacy_compatibility() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let legacy = "## café\r\n<!-- skill-id: legacy -->\r\n\r\nA drink.\r\n\r\n### 匹配写法\r\n\r\n- café\r\n";
        fs::write(dir.path().join(FILE_NAME), legacy)?;
        let book = SkillBook::load(dir.path())?;
        let skill = book.skills()[0].clone();
        assert_eq!(skill.heuristic, HeuristicMatcher::default());
        book.upsert(dir.path(), &skill)?;
        assert_eq!(fs::read_to_string(dir.path().join(FILE_NAME))?, legacy);

        let mut grammar = Skill {
            title: "Postmodifier".into(),
            summary: "A participial phrase modifying a noun.".into(),
            examples: vec!["The man standing there.".into()],
            anti_examples: vec!["He is standing there.".into()],
            match_mode: MatchMode::Grammar,
            prefilter: GrammarPrefilter::EnPresentParticiple,
            enabled: true,
            ..Default::default()
        };
        let script = "function match(text, ctx) {\n  // `````````\n  return [];\n}";
        grammar.heuristic = HeuristicMatcher {
            status: HeuristicStatus::Ready,
            compiler_version: 1,
            source_hash: String::new(),
            eval_summary: "1/1 examples, 0/1 anti_examples, 0% sample".into(),
            script: script.into(),
        };
        let book = SkillBook::load(dir.path())?.upsert(dir.path(), &grammar)?;
        assert_eq!(book.skills().len(), 2);
        let saved = book.skills().last().unwrap().clone();
        assert_eq!(saved.heuristic.status, HeuristicStatus::Ready);
        assert_eq!(saved.heuristic.script, script);
        assert!(!saved.heuristic.source_hash.is_empty());
        let raw = fs::read_to_string(dir.path().join(FILE_NAME))?;
        assert!(raw.contains("### 匹配规则"));
        assert!(raw.contains("- 状态: ready"));
        assert!(raw.contains("- 版本: 1"));
        assert!(raw.contains("- 摘要: 1/1 examples, 0/1 anti_examples, 0% sample"));
        assert!(raw.contains("js skill-matcher"));
        let reloaded = SkillBook::load(dir.path())?
            .skills()
            .last()
            .unwrap()
            .clone();
        assert_eq!(reloaded, saved);

        let mut edited = reloaded.clone();
        edited.heuristic.status = HeuristicStatus::Disabled;
        edited.heuristic.script =
            "function match(text, ctx) { return [{ startToken: 0, endToken: 0 }]; }".into();
        let old_revision = saved.heuristic_revision();
        let book = book.upsert(dir.path(), &edited)?;
        let target = book.skills().last().unwrap();
        assert_eq!(target, &edited);
        assert_ne!(edited.heuristic_revision(), old_revision);
        assert_eq!(
            &SkillBook::load(dir.path())?.skills().last().unwrap(),
            &&edited
        );

        edited.heuristic = HeuristicMatcher::default();
        let book = book.upsert(dir.path(), &edited)?;
        let target = book.skills().last().unwrap();
        assert_eq!(target, &edited);
        let raw = fs::read_to_string(dir.path().join(FILE_NAME))?;
        assert!(!raw.contains("匹配规则"));

        // Unknown sections from newer files are ignored safely.
        let unknown = "## Future\n<!-- skill-id: future -->\n\nNote.\n\n### 未来字段\n\n- x\n";
        let book = SkillBook::from_raw(unknown.into(), true)?;
        assert_eq!(book.skills().len(), 1);
        Ok(())
    }

    #[test]
    fn lexical_markdown_unchanged_and_english_anti_examples() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let raw = "## café\r\n<!-- skill-id: legacy -->\r\n\r\nA drink.\r\n\r\n### 匹配写法\r\n\r\n- café\r\n";
        fs::write(dir.path().join(FILE_NAME), raw)?;
        let book = SkillBook::load(dir.path())?;
        let skill = &book.skills()[0];
        assert_eq!(skill.match_mode, MatchMode::Lexical);
        assert_eq!(skill.prefilter, GrammarPrefilter::Any);
        assert_eq!(render_new_entry(skill, "\r\n"), raw);
        book.upsert(dir.path(), skill)?;
        assert_eq!(fs::read_to_string(dir.path().join(FILE_NAME))?, raw);
        let english = SkillBook::from_raw(
            "## Structure\n<!-- match_mode: grammar -->\n### Anti-examples\n- Wrong structure\n"
                .into(),
            true,
        )?;
        assert_eq!(english.skills()[0].anti_examples, ["Wrong structure"]);
        Ok(())
    }
}
