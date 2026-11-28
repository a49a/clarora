use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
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
                cues.push(Cue { start, end, text });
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
            format!(
                "{}\n{} --> {}\n{}\n\n",
                i + 1,
                stamp(c.start),
                stamp(c.end),
                c.text
            )
        })
        .collect()
}
fn chinese(text: &str) -> bool {
    text.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c))
}
pub fn merge(existing: &[Cue], new: &[Cue], zh: bool) -> Result<Vec<Cue>> {
    ensure!(!new.is_empty(), "字幕没有有效时间轴");
    ensure!(
        new.iter().any(|c| c.text.lines().any(|s| chinese(s) == zh)),
        "字幕没有所选语言"
    );
    let mut times = existing
        .iter()
        .chain(new)
        .flat_map(|c| [c.start, c.end])
        .collect::<Vec<_>>();
    times.sort_by(f64::total_cmp);
    times.dedup();
    let mut output: Vec<Cue> = vec![];
    for pair in times.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let mid = (a + b) / 2.;
        let old = existing
            .iter()
            .filter(|c| c.start <= mid && c.end > mid)
            .flat_map(|c| c.text.lines())
            .filter(|line| chinese(line) != zh);
        let incoming = new
            .iter()
            .filter(|c| c.start <= mid && c.end > mid)
            .flat_map(|c| c.text.lines())
            .filter(|line| chinese(line) == zh);
        let mut text = old.chain(incoming).collect::<Vec<_>>();
        text.sort_by_key(|s| chinese(s));
        text.dedup();
        let text = text.join("\n");
        if text.is_empty() {
            continue;
        }
        if let Some(last) = output.last_mut()
            && last.text == text
            && (last.end - a).abs() < 0.001
        {
            last.end = b;
            continue;
        }
        output.push(Cue {
            start: a,
            end: b,
            text,
        });
    }
    Ok(output)
}
pub fn languages(cues: &[Cue]) -> (String, String) {
    let all = cues.iter().flat_map(|c| c.text.lines()).collect::<Vec<_>>();
    let en = all
        .iter()
        .filter(|s| !chinese(s))
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    let zh = all
        .iter()
        .filter(|s| chinese(s))
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    if en.is_empty() {
        return (zh, String::new());
    }
    if zh.is_empty() {
        // Spanish (and other Latin-script) bilingual files have no CJK: use
        // the first line as source and the remaining line(s) as translation
        // when most cues are genuinely bilingual.
        let bilingual = cues
            .iter()
            .filter(|cue| {
                cue.text
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .count()
                    >= 2
            })
            .count();
        if !cues.is_empty() && bilingual * 2 >= cues.len() {
            let source = cues
                .iter()
                .filter_map(|cue| cue.text.lines().next())
                .collect::<Vec<_>>()
                .join(
                    "
",
                );
            let translation = cues
                .iter()
                .flat_map(|cue| cue.text.lines().skip(1))
                .filter(|line| !line.trim().is_empty())
                .collect::<Vec<_>>()
                .join(
                    "
",
                );
            return (source, translation);
        }
    }
    (en, zh)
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
