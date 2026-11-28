//! Translation target language shared by subtitles, AI prompts and settings.

use crate::data::Library;
use anyhow::{Result, ensure};

pub const SETTING: &str = "translation_target_lang";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetLang {
    Zh,
    Es,
}

impl TargetLang {
    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim().to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "zh-hans" => Some(Self::Zh),
            "es" | "es-es" => Some(Self::Es),
            _ => None,
        }
    }

    pub fn from_library(lib: &Library) -> Self {
        lib.setting(SETTING)
            .ok()
            .as_deref()
            .and_then(Self::from_code)
            .unwrap_or(Self::Zh)
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Zh => "zh",
            Self::Es => "es",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Zh => "中文 (简体)",
            Self::Es => "Español",
        }
    }

    pub fn prompt(self) -> &'static str {
        match self {
            Self::Zh => {
                "把每条字幕翻译为简体中文。只返回 JSON 数组，每个对象包含 id 和 text，保持条数和 id。不要输出解释。"
            }
            Self::Es => {
                "Translate each English subtitle into natural Spanish (Español). Keep the meaning and tone. Return ONLY a JSON array where each object has \"id\" and \"text\", preserving the exact count and ids. Do not output Chinese or explanations."
            }
        }
    }

    pub fn explanation(self) -> &'static str {
        match self {
            Self::Zh => "简短中文解释",
            Self::Es => "breve explicación en español",
        }
    }

    fn has_cjk(text: &str) -> bool {
        text.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c))
    }

    pub fn validate(self, original: &str, translation: &str) -> Result<()> {
        let translation = translation.trim();
        ensure!(!translation.is_empty(), "模型未返回有效译文");
        ensure!(
            translation.chars().any(|c| c.is_alphabetic()),
            "模型未返回有效{}译文",
            if self == Self::Es {
                "西班牙语"
            } else {
                "中文"
            }
        );
        ensure!(
            translation.chars().count() < original.chars().count() * 4 + 200,
            "模型返回的译文异常过长"
        );
        match self {
            Self::Zh => ensure!(Self::has_cjk(translation), "模型未返回有效中文译文"),
            Self::Es => ensure!(
                !Self::has_cjk(translation),
                "模型返回了中文；请确认西班牙语翻译指令"
            ),
        }
        Ok(())
    }

    /// Extract the source line(s) from a cue, dropping a translation that already
    /// matches the active target (for example en+zh when target is es).
    pub fn source_text(self, text: &str) -> String {
        let lines: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if lines.is_empty() {
            return String::new();
        }
        if self == Self::Zh || (self == Self::Es && Self::has_cjk(text)) {
            // Existing bilingual files: never translate the translation line
            // again. Chinese targets drop CJK; Spanish targets drop Spanish
            // only when a CJK translation is present.
            return lines
                .iter()
                .filter(|line| {
                    !Self::has_cjk(line) && line.chars().any(|c| c.is_ascii_alphabetic())
                })
                .copied()
                .collect::<Vec<_>>()
                .join("\n");
        }
        if self == Self::Es && lines.len() >= 2 {
            // en+es files are both Latin script; the first line is the source.
            return lines[0].to_string();
        }
        lines.join("\n")
    }

    pub fn translation_line(self, text: &str) -> String {
        if self == Self::Es {
            let lines: Vec<&str> = text
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            return lines.last().copied().unwrap_or("").to_string();
        }
        text.lines()
            .filter(|line| Self::has_cjk(line))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn has_translation(self, text: &str, source: &str) -> bool {
        let translated = self.translation_line(text);
        !translated.is_empty()
            && translated.trim() != source.trim()
            && self.validate(source, &translated).is_ok()
    }
}
