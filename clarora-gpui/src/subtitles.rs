use crate::language::TargetLang;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub language: TargetLang,
    pub source_lines: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<Track>,
}

impl Cue {
    pub fn with_parts(
        start: f64,
        end: f64,
        source: &str,
        translation: &str,
        language: Option<TargetLang>,
    ) -> Self {
        Self {
            start,
            end,
            text: [source, translation]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
            track: language.map(|language| Track {
                language,
                source_lines: source.lines().count(),
            }),
        }
    }

    pub fn parts(&self) -> (String, String) {
        if let Some(track) = self.track {
            let mut lines = self.text.lines();
            let source = lines
                .by_ref()
                .take(track.source_lines)
                .collect::<Vec<_>>()
                .join("\n");
            (source, lines.collect::<Vec<_>>().join("\n"))
        } else {
            legacy_parts(&self.text)
        }
    }

    pub fn translation_language(&self) -> Option<TargetLang> {
        match self.track {
            Some(track) => self
                .text
                .lines()
                .nth(track.source_lines)
                .map(|_| track.language),
            None => chinese(&self.text).then_some(TargetLang::Zh),
        }
    }
}

fn legacy_parts(text: &str) -> (String, String) {
    let (translation, source): (Vec<_>, Vec<_>) = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .partition(|line| chinese(line));
    (source.join("\n"), translation.join("\n"))
}

pub struct Word {
    pub text: String,
    pub start: f64,
    pub end: f64,
}
/// Matches the original client's character-offset interpolation; not acoustic word alignment.
pub fn words(cue: &Cue) -> Vec<Word> {
    let (original, _) = languages(std::slice::from_ref(cue));
    let count = original.chars().count().max(1) as f64;
    let mut cursor = 0;
    original
        .split_whitespace()
        .map(|word| {
            let start = original[cursor..]
                .find(word)
                .map(|i| i + cursor)
                .unwrap_or(cursor);
            let offset = original[..start].chars().count() as f64;
            cursor = start + word.len();
            Word {
                text: word.into(),
                start: cue.start + (cue.end - cue.start) * offset / count,
                end: cue.start
                    + (cue.end - cue.start) * (offset + word.chars().count() as f64) / count,
            }
        })
        .collect()
}
pub fn excerpt(cues: &[Cue], a: f64, b: f64) -> (String, String) {
    let selected = cues
        .iter()
        .filter(|c| c.end > a && c.start < b)
        .cloned()
        .collect::<Vec<_>>();
    let text = selected
        .iter()
        .flat_map(words)
        .filter(|w| w.end > a + 0.0001 && w.start < b - 0.0001)
        .map(|w| w.text)
        .collect::<Vec<_>>()
        .join(" ");
    let (_, translation) = languages(&selected);
    (text, translation)
}
fn timestamp(text: &str) -> Option<f64> {
    let parts = text
        .replace(',', ".")
        .split(':')
        .map(str::parse::<f64>)
        .collect::<std::result::Result<Vec<_>, _>>()
        .ok()?;
    let time = match parts.as_slice() {
        [m, s] => m * 60. + s,
        [h, m, s] => h * 3600. + m * 60. + s,
        _ => return None,
    };
    (time.is_finite() && time >= 0.).then_some(time)
}
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        let candidate = &rest[index..];
        let decoded = candidate
            .find(';')
            .filter(|&end| end <= 10)
            .and_then(|end| {
                let name = &candidate[1..end];
                let value = match name {
                    "nbsp" => Some(' '),
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ => name.strip_prefix('#').and_then(|number| {
                        let hex = number
                            .strip_prefix('x')
                            .or_else(|| number.strip_prefix('X'));
                        let value = if let Some(hex) = hex {
                            u32::from_str_radix(hex, 16).ok()
                        } else {
                            number.parse::<u32>().ok()
                        };
                        value.and_then(char::from_u32)
                    }),
                };
                value.map(|value| (value, end + 1))
            });
        if let Some((value, consumed)) = decoded {
            out.push(value);
            rest = &candidate[consumed..];
        } else {
            out.push('&');
            rest = &candidate[1..];
        }
    }
    out.push_str(rest);
    out
}
pub fn parse(body: &str) -> Vec<Cue> {
    let body = body.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let lines = body.lines().collect::<Vec<_>>();
    let mut cues = vec![];
    let mut i = 0;
    let tags = regex::Regex::new("<[^>]*>").unwrap();
    while i < lines.len() {
        if let Some((a, b)) = lines[i].split_once("-->")
            && let (Some(start), Some(end)) = (
                timestamp(a.trim()),
                timestamp(b.split_whitespace().next().unwrap_or("")),
            )
        {
            let track = b.split_whitespace().skip(1).find_map(|part| {
                let (language, lines) = part.strip_prefix("clarora:")?.split_once(':')?;
                Some(Track {
                    language: TargetLang::from_code(language)?,
                    source_lines: lines.parse().ok()?,
                })
            });
            i += 1;
            let mut text = vec![];
            while i < lines.len() && !lines[i].trim().is_empty() {
                text.push(lines[i]);
                i += 1
            }
            let text = text.join("\n");
            let text = tags.replace_all(&text, "");
            let text = decode_entities(&text);
            if end > start && !text.trim().is_empty() {
                let track = track.filter(|track| track.source_lines <= text.lines().count());
                cues.push(Cue {
                    start,
                    end,
                    text,
                    track,
                });
            }
            continue;
        }
        i += 1;
    }
    if cues.is_empty() && !body.contains("-->") {
        let mut start = 0.;
        for line in lines {
            if !line.trim().is_empty() {
                let end = start + (line.chars().count() as f64 / 13.).clamp(2., 12.);
                cues.push(Cue {
                    start,
                    end,
                    text: decode_entities(line.trim()),
                    track: None,
                });
                start = end;
            }
        }
    }
    cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    cues
}
fn stamp(t: f64) -> String {
    let n = (t * 1000.).round() as u64;
    format!(
        "{:02}:{:02}:{:02},{:03}",
        n / 3600000,
        n / 60000 % 60,
        n / 1000 % 60,
        n % 1000
    )
}
pub fn srt(cues: &[Cue]) -> String {
    cues.iter()
        .enumerate()
        .map(|(i, c)| {
            // Preserve the per-cue boundary without inserting metadata into displayed text.
            let marker = c
                .track
                .map(|track| format!(" clarora:{}:{}", track.language.code(), track.source_lines))
                .unwrap_or_default();
            format!(
                "{}\n{} --> {}{marker}\n{}\n\n",
                i + 1,
                stamp(c.start),
                stamp(c.end),
                c.text
            )
        })
        .collect()
}
pub fn has_chinese_line(text: &str) -> bool {
    chinese(text)
}

fn chinese(text: &str) -> bool {
    text.chars().any(|c| matches!(c as u32, 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x323af))
}
/// Older generated Spanish tracks always used one source line and one
/// translation line. Early manual imports used the same language suffix with
/// no reliable per-cue boundary, so only upgrade known generated files.
pub fn parse_saved(body: &str, uri: &str) -> Vec<Cue> {
    let mut cues = parse(body);
    let name = uri.rsplit(['/', '\\']).next().unwrap_or("");
    if (name.starts_with("audio-batch-") || name.starts_with("video-")) && name.ends_with("-es.srt")
    {
        for cue in cues
            .iter_mut()
            .filter(|cue| cue.track.is_none() && !chinese(&cue.text))
        {
            cue.track = Some(Track {
                language: TargetLang::Es,
                source_lines: 1,
            });
        }
    }
    cues
}

pub fn has_translation(cues: &[Cue], target: TargetLang) -> bool {
    cues.iter()
        .any(|cue| cue.translation_language() == Some(target))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Import {
    English,
    Translation(TargetLang),
    Bilingual(TargetLang),
}

impl Import {
    fn parts(self, cue: &Cue) -> (String, String) {
        match self {
            Self::English => (cue.parts().0, String::new()),
            Self::Translation(_) => (String::new(), cue.text.trim().into()),
            Self::Bilingual(lang) if cue.track.is_some_and(|track| track.language == lang) => {
                cue.parts()
            }
            Self::Bilingual(_) if cue.text.lines().any(|line| line.trim() == "---") => {
                let mut lines = cue.text.lines();
                let source = lines
                    .by_ref()
                    .take_while(|line| line.trim() != "---")
                    .collect::<Vec<_>>()
                    .join("\n");
                (source, lines.collect::<Vec<_>>().join("\n"))
            }
            Self::Bilingual(TargetLang::Zh) => legacy_parts(&cue.text),
            Self::Bilingual(TargetLang::Es) => {
                let (source, translation) = cue.text.split_once('\n').unwrap_or((&cue.text, ""));
                (source.trim().into(), translation.trim().into())
            }
        }
    }
}

pub fn merge(existing: &[Cue], new: &[Cue], zh: bool) -> Result<Vec<Cue>> {
    merge_import(
        existing,
        new,
        if zh {
            Import::Translation(TargetLang::Zh)
        } else {
            Import::English
        },
    )
}

/// Replace the selected language, aligning the retained language by timestamp.
/// A bilingual import supplies both languages and replaces both tracks.
pub fn merge_import(existing: &[Cue], incoming: &[Cue], import: Import) -> Result<Vec<Cue>> {
    let language = match import {
        Import::English => existing.iter().find_map(Cue::translation_language),
        Import::Translation(lang) | Import::Bilingual(lang) => Some(lang),
    };
    let mut source = Vec::new();
    let mut translation = Vec::new();
    let collect = |source: &mut Vec<Cue>,
                   translation: &mut Vec<Cue>,
                   cue: &Cue,
                   parts: (String, String)| {
        if cue.start.is_finite() && cue.end.is_finite() && cue.start >= 0. && cue.end > cue.start {
            for (text, track) in [(parts.0, source), (parts.1, translation)] {
                if !text.is_empty() {
                    track.push(Cue::with_parts(cue.start, cue.end, &text, "", None));
                }
            }
        }
    };
    for cue in incoming {
        collect(&mut source, &mut translation, cue, import.parts(cue));
    }
    let has_import = match import {
        Import::English => source
            .iter()
            .any(|cue| cue.text.chars().any(char::is_alphabetic)),
        Import::Translation(lang) | Import::Bilingual(lang) => {
            translation.iter().any(|cue| match lang {
                TargetLang::Zh => chinese(&cue.text),
                TargetLang::Es => cue.text.chars().any(char::is_alphabetic) && !chinese(&cue.text),
            })
        }
    };
    ensure!(has_import, "字幕没有所选语言或有效时间轴");
    for cue in existing {
        let (old_source, old_translation) = cue.parts();
        match import {
            Import::English if cue.translation_language() == language => {
                collect(
                    &mut source,
                    &mut translation,
                    cue,
                    (String::new(), old_translation),
                );
            }
            Import::Translation(_) => collect(
                &mut source,
                &mut translation,
                cue,
                (old_source, String::new()),
            ),
            _ => {}
        }
    }
    let mut times = source
        .iter()
        .chain(&translation)
        .flat_map(|cue| [cue.start, cue.end])
        .collect::<Vec<_>>();
    times.sort_by(f64::total_cmp);
    times.dedup();
    let mut output: Vec<Cue> = Vec::new();
    for pair in times.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        let active = |cues: &[Cue]| {
            let mut seen = std::collections::HashSet::new();
            cues.iter()
                .filter(|cue| cue.start < end && cue.end > start && seen.insert(&cue.text))
                .map(|cue| cue.text.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let (source, translation) = (active(&source), active(&translation));
        if source.is_empty() && translation.is_empty() {
            continue;
        }
        let cue = Cue::with_parts(start, end, &source, &translation, language);
        if let Some(last) = output.last_mut()
            && last.text == cue.text
            && last.track == cue.track
            && last.end == start
        {
            last.end = end;
        } else {
            output.push(cue);
        }
    }
    Ok(output)
}

pub fn languages(cues: &[Cue]) -> (String, String) {
    let (source, translation): (Vec<_>, Vec<_>) = cues.iter().map(Cue::parts).unzip();
    let join = |texts: Vec<String>| {
        texts
            .into_iter()
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let (source, translation) = (join(source), join(translation));
    if source.is_empty() && cues.iter().all(|cue| cue.track.is_none()) {
        // Unmarked Chinese material remains usable as standalone original text.
        (translation, String::new())
    } else {
        (source, translation)
    }
}

/// Returns `true` when every non-empty line in a subtitle cue consists solely
/// of non-speech stage/sound-effect annotations such as `(bell chimes)`,
/// `（铃声响）`, `[Music]`, `【掌声】`, `*beep*`, or bare music notes (`♪`).
/// Any spoken text outside those markers returns `false`.
pub fn is_non_speech_cue(text: &str) -> bool {
    let mut has_line = false;
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        has_line = true;
        if !is_non_speech_line(line) {
            return false;
        }
    }
    has_line
}

fn is_non_speech_line(line: &str) -> bool {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    let mut saw_marker = false;
    while i < chars.len() {
        let ch = chars[i];
        if let Some(close) = match ch {
            '(' => Some(')'),
            '[' => Some(']'),
            '（' => Some('）'),
            '【' => Some('】'),
            '*' => Some('*'),
            _ => None,
        } {
            let mut depth = 1usize;
            let mut j = i + 1;
            while j < chars.len() && depth > 0 {
                if ch != '*' && chars[j] == ch {
                    depth += 1;
                } else if chars[j] == close {
                    depth -= 1;
                }
                j += 1;
            }
            if depth != 0 {
                return false;
            }
            if ch == '*' && !is_asterisk_sfx(&chars[i + 1..j - 1]) {
                return false;
            }
            saw_marker = true;
            i = j;
        } else if matches!(ch, '♪' | '♫' | '♬' | '♩' | '🎵' | '🎶') {
            saw_marker = true;
            i += 1;
        } else if ch.is_whitespace()
            || matches!(
                ch,
                '-' | '–'
                    | '—'
                    | '.'
                    | '。'
                    | ','
                    | '，'
                    | '!'
                    | '！'
                    | '?'
                    | '？'
                    | ':'
                    | '：'
                    | ';'
                    | '；'
                    | '/'
                    | '·'
                    | '…'
                    | '~'
            )
        {
            i += 1;
        } else {
            return false;
        }
    }
    saw_marker
}

fn is_asterisk_sfx(inner: &[char]) -> bool {
    let text: String = inner.iter().collect();
    let trimmed = text.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| matches!(c, '?' | '!' | '.' | '？' | '！' | '。' | '\'' | '’'))
    {
        return false;
    }
    const CJK_SFX: &[&str] = &["铃", "掌声", "音乐", "笑声", "叹气", "咳嗽", "敲门", "警报"];
    if CJK_SFX.iter().any(|kw| trimmed.contains(kw)) {
        return trimmed.chars().count() <= 8;
    }
    let words: Vec<String> = trimmed
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_ascii_lowercase())
        .collect();
    if words.is_empty() || words.len() > 4 {
        return false;
    }
    const NON_SFX_WORDS: &[&str] = &[
        "i", "you", "we", "they", "he", "she", "it", "my", "your", "our", "love", "like", "need",
        "want", "bring", "have", "has", "had", "was", "were", "is", "are", "am", "will", "would",
        "can", "could", "during", "after", "before",
    ];
    if words.iter().any(|w| NON_SFX_WORDS.contains(&w.as_str())) {
        return false;
    }
    const SFX_WORDS: &[&str] = &[
        "beep",
        "beeps",
        "beeping",
        "bell",
        "bells",
        "chime",
        "chimes",
        "chiming",
        "music",
        "applause",
        "clap",
        "claps",
        "clapping",
        "cough",
        "coughs",
        "coughing",
        "sigh",
        "sighs",
        "sighing",
        "laugh",
        "laughs",
        "laughing",
        "laughter",
        "giggle",
        "giggles",
        "giggling",
        "chuckle",
        "chuckles",
        "chuckling",
        "snort",
        "snorts",
        "groan",
        "groans",
        "gasp",
        "gasps",
        "ring",
        "rings",
        "ringing",
        "click",
        "clicks",
        "clicking",
        "buzz",
        "buzzes",
        "buzzing",
        "ding",
        "dings",
        "tone",
        "tones",
        "silence",
        "static",
        "footstep",
        "footsteps",
        "door",
        "phone",
        "alarm",
        "siren",
        "sirens",
        "thunder",
        "rain",
        "wind",
        "cheer",
        "cheers",
        "cheering",
        "horn",
        "horns",
        "whistle",
        "whistles",
        "whistling",
        "knock",
        "knocks",
        "knocking",
    ];
    words.iter().any(|w| SFX_WORDS.contains(&w.as_str()))
}

/// A boundary anchored inside a word cell; wraps with that word in the native UI.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct WordEdge {
    pub cue: usize,
    pub word: usize,
    pub fraction: f32,
}
#[derive(Clone, Copy, Debug, Serialize)]
pub struct SelectionEdges {
    pub start: WordEdge,
    pub end: WordEdge,
}
/// Project the actual A/B range onto the first/last overlapping subtitle word.
/// A boundary in a subtitle gap snaps inward; an entirely empty gap has no marks.
pub fn selection_edges(cues: &[Cue], a: Option<f64>, b: Option<f64>) -> Option<SelectionEdges> {
    let (a, b) = a
        .zip(b)
        .filter(|(a, b)| a.is_finite() && b.is_finite() && *a >= 0. && b > a)?;
    let overlaps = |c: &Cue| c.end > a && c.start < b;
    let start = cues
        .iter()
        .enumerate()
        .filter(|(_, c)| overlaps(c))
        .find_map(|(i, c)| {
            words(c)
                .iter()
                .enumerate()
                .find(|(_, w)| w.end > a && w.start < b)
                .map(|(j, w)| WordEdge {
                    cue: i,
                    word: j,
                    fraction: ((a - w.start) / (w.end - w.start)).clamp(0., 1.) as f32,
                })
        })?;
    let end = cues
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, c)| overlaps(c))
        .find_map(|(i, c)| {
            words(c)
                .iter()
                .enumerate()
                .rev()
                .find(|(_, w)| w.end > a && w.start < b)
                .map(|(j, w)| WordEdge {
                    cue: i,
                    word: j,
                    fraction: ((b - w.start) / (w.end - w.start)).clamp(0., 1.) as f32,
                })
        })?;
    Some(SelectionEdges { start, end })
}
